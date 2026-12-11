use super::*;

struct TestObject;

impl TestObject {
    fn new() -> Self {
        TestObject
    }
}

impl Object for TestObject {
    crate::interfaces! { TestObject { dyn Object } }
}

#[test]
fn test_register_and_get() {
    let mut com = COM::new();
    com.register_class(0xDEADBEEF, || Box::new(TestObject::new()));
    let obj = com.get_class_object(0xDEADBEEF, crate::object::IID_OBJECT);
    assert!(obj.is_some());
}

struct FakeClock {
    now: std::cell::Cell<i64>,
    local: LocalTime,
    sleeps: std::cell::Cell<u32>,
}

impl GuidClock for FakeClock {
    fn now(&self) -> i64 {
        self.now.get()
    }
    fn local(&self, _t: i64) -> LocalTime {
        self.local
    }
    fn sleep_quarter_second(&self) {
        self.sleeps.set(self.sleeps.get() + 1);
        if self.sleeps.get().is_multiple_of(4) {
            self.now.set(self.now.get() + 1);
        }
    }
}

// 2026-11-13 10:20:30 local; 1997-02-02 is Julian day 2450482.
fn clock() -> FakeClock {
    FakeClock {
        now: std::cell::Cell::new(1_000),
        local: LocalTime { sec: 30, min: 20, hour: 10, mday: 13, mon: 10, year: 126 },
        sleeps: std::cell::Cell::new(0),
    }
}

const SECONDS_2026_11_13_102030: u32 = (2_461_358 - 2_450_482) * 86_400 + 10 * 3600 + 20 * 60 + 30;

#[test]
fn guid_seconds_count_from_february_1997() {
    let midnight = LocalTime { sec: 0, min: 0, hour: 0, mday: 2, mon: 1, year: 97 };
    assert_eq!(guid_gen_seconds(midnight, midnight), 0);
    let next = LocalTime { sec: 1, min: 0, hour: 0, mday: 3, mon: 1, year: 97 };
    assert_eq!(guid_gen_seconds(next, next), 86_401);
    let c = clock();
    assert_eq!(crate::date::JulianDate::new(11, 13, 2026).jday(), 2_461_358);
    assert_eq!(guid_gen_seconds(c.local, c.local), SECONDS_2026_11_13_102030);
}

#[test]
fn create_guid_packs_random_bits_and_waits_a_second() {
    let com = COM::with_seed(12345);
    let mut rng = crate::random::Random::new(12345);
    let c = clock();
    let a = com.create_guid_with(&c);
    assert_eq!(a, rng.random_uint32_uniform(8) << 29 | SECONDS_2026_11_13_102030 & 0x1FFF_FFFF);
    assert_eq!(c.sleeps.get(), 0);
    let b = com.create_guid_with(&c);
    assert_eq!(b, rng.random_uint32_uniform(8) << 29 | SECONDS_2026_11_13_102030 & 0x1FFF_FFFF);
    // The second call had to wait for time(0) to reach the stored next second.
    assert_eq!(c.sleeps.get(), 4);
    assert_eq!(c.now.get(), 1_001);
}

#[test]
fn create_guids_use_index_bits_and_reserve_seconds() {
    let com = COM::with_seed(1);
    let c = clock();
    let ids = com.create_guids_with(10, &c);
    let s = SECONDS_2026_11_13_102030;
    for (i, id) in ids.iter().enumerate() {
        let i = i.trunc::<u32>();
        assert_eq!(*id, (s + (i >> 3)) & 0x1FFF_FFFF | (i & 7) << 29);
    }
    assert_eq!(com.create_guids_with(0, &c), [] as [u32; 0]);
    // (10 + 7) / 8 = 2 seconds reserved.
    com.create_guid_with(&c);
    assert_eq!(c.now.get(), 1_002);
}

#[test]
fn get_class_object_falls_back_to_framework_and_root_director() {
    let mut com = COM::new();
    assert!(com.get_class_object(CLSID_GZFRAMEWORK, crate::object::IID_OBJECT).is_none());
    com.real_init(
        std::rc::Rc::new(|iid| (iid == 101).then(|| Box::new(TestObject::new()) as Box<dyn Object>)),
        "/Applications/SimCity 4.app",
    );
    assert!(com.get_class_object(CLSID_GZFRAMEWORK, 101).is_some());
    assert!(com.get_class_object(CLSID_GZFRAMEWORK, 5).is_none());
    let mut child = COMDllDirector::new();
    child.add_class(0x1234, || Box::new(TestObject::new()));
    com.root_director_mut().add_director(child);
    assert!(com.get_class_object(0x1234, crate::object::IID_OBJECT).is_some());
    assert!(com.get_class_object(0x1234, 77).is_none());
}

#[test]
fn add_library_never_loads_on_mac() {
    let mut com = COM::new();
    assert!(!com.add_library("/Plugins/a.dylib"));
    assert!(com.add_library("/Plugins/a.dylib"));
    assert_eq!(com.libraries().collect::<Vec<_>>(), vec!["/Plugins/a.dylib"]);
}

/// The clock the GUID sequences below were taken with: `time()` is a counter that every
/// fourth 250 ms sleep moves one second forward, `localtime` is UTC.
struct CounterClock {
    now: std::cell::Cell<i64>,
    sleeps: std::cell::Cell<u32>,
}

fn utc(t: i64) -> LocalTime {
    let (days, secs) = (t.div_euclid(86_400), t.rem_euclid(86_400).trunc::<u32>());
    let (m, d, y) = crate::date::JulianDate::from_jday((days + 2_440_588).trunc::<u32>()).mdy();
    LocalTime { sec: secs % 60, min: secs / 60 % 60, hour: secs / 3600, mday: d, mon: m - 1, year: y - 1900 }
}

impl GuidClock for CounterClock {
    fn now(&self) -> i64 {
        self.now.get()
    }
    fn local(&self, t: i64) -> LocalTime {
        utc(t)
    }
    fn sleep_quarter_second(&self) {
        self.sleeps.set(self.sleeps.get() + 1);
        if self.sleeps.get().is_multiple_of(4) {
            self.now.set(self.now.get() + 1);
        }
    }
}

// Expected values below are the reference results of `GetGuidGenSeconds`, `CreateGuid` and `CreateGuids`, computed with the clock above and TZ=UTC.

#[test]
fn guid_gen_seconds_from_local_time() {
    // (time, tm_sec, tm_min, tm_hour, tm_mday, tm_mon, tm_year, original GetGuidGenSeconds)
    let original: [(i64, [u32; 6], u32); 17] = [
        (0, [0, 0, 0, 1, 0, 70], 3_440_125_696),
        (854_841_600, [0, 0, 0, 2, 1, 97], 0),
        (854_928_001, [1, 0, 0, 3, 1, 97], 86_401),
        (1_000_000_000, [40, 46, 1, 9, 8, 101], 145_158_400),
        (1_709_251_199, [59, 59, 23, 29, 1, 124], 854_409_599),
        (1_709_251_200, [0, 0, 0, 1, 2, 124], 854_409_600),
        (1_794_567_890, [50, 4, 11, 13, 10, 126], 939_726_290),
        (2_085_978_495, [15, 28, 6, 7, 1, 136], 1_231_136_895),
        (2_085_978_496, [16, 28, 6, 7, 1, 136], 1_231_136_896),
        (2_085_978_497, [17, 28, 6, 7, 1, 136], 1_231_136_897),
        (2_086_000_000, [40, 26, 12, 7, 1, 136], 1_231_158_400),
        (2_090_000_000, [20, 33, 19, 24, 2, 136], 1_235_158_400),
        // From 2037-02-07 on (49711 days after the reference date) the day count times 86400 no longer fits in 32 bits, and the result is 63104 s ahead.
        (2_147_483_647, [7, 14, 3, 19, 0, 138], 1_292_705_151),
        (2_147_483_648, [8, 14, 3, 19, 0, 138], 1_292_705_152),
        (2_200_000_000, [40, 6, 23, 18, 8, 139], 1_345_135_104),
        (4_102_444_800, [0, 0, 0, 1, 0, 200], 3_247_666_304),
        (4_102_444_799, [59, 59, 23, 31, 11, 199], 3_247_579_903),
    ];
    for (t, tm, seconds) in original {
        let local = LocalTime { sec: tm[0], min: tm[1], hour: tm[2], mday: tm[3], mon: tm[4], year: tm[5] };
        assert_eq!(utc(t), local, "the test's UTC calendar at {t}");
        assert_eq!(guid_gen_seconds(local, local), seconds, "at {t}");
    }
    assert_eq!(1_292_705_151 - (2_147_483_647u32 - 854_841_600), 63_104);
}

/// One GUID sequence: four `CreateGuid`, `CreateGuids` of 1, 10, 0, 17 and 8,
/// one more `CreateGuid`, on a COM whose Random was seeded with 12345.
/// Each step: (GUIDs, `time()` afterwards, sleeps so far, next time afterwards).
// The ten-step reference table is passed by value once per test.
#[allow(clippy::large_types_passed_by_value)]
fn check_sequence(start: i64, original: [(&[u32], i64, u32, i32); 10]) {
    let com = COM::with_seed(12345);
    let clock = CounterClock { now: std::cell::Cell::new(start), sleeps: std::cell::Cell::new(0) };
    let counts = [None, None, None, None, Some(1), Some(10), Some(0), Some(17), Some(8), None];
    for (step, ((guids, now, sleeps, next), count)) in original.into_iter().zip(counts).enumerate() {
        let got = match count {
            None => vec![com.create_guid_with(&clock)],
            Some(n) => com.create_guids_with(n, &clock),
        };
        assert_eq!(got, guids, "start {start} step {step}");
        assert_eq!(
            (clock.now.get(), clock.sleeps.get(), com.guid.lock().unwrap().next_time),
            (now, sleeps, next),
            "start {start} step {step}"
        );
    }
}

#[test]
fn create_guid_sequence_for_a_seed() {
    check_sequence(
        1_794_567_890,
        [
            (&[402_855_378], 1_794_567_890, 0, 1_794_567_891),
            (&[4_160_951_763], 1_794_567_891, 4, 1_794_567_892),
            (&[2_013_468_116], 1_794_567_892, 8, 1_794_567_893),
            (&[3_624_080_853], 1_794_567_893, 12, 1_794_567_894),
            (&[402_855_382], 1_794_567_894, 16, 1_794_567_895),
            (
                &[
                    402_855_383,
                    939_726_295,
                    1_476_597_207,
                    2_013_468_119,
                    2_550_339_031,
                    3_087_209_943,
                    3_624_080_855,
                    4_160_951_767,
                    402_855_384,
                    939_726_296,
                ],
                1_794_567_895,
                20,
                1_794_567_897,
            ),
            (&[], 1_794_567_895, 20, 1_794_567_897),
            (
                &[
                    402_855_385,
                    939_726_297,
                    1_476_597_209,
                    2_013_468_121,
                    2_550_339_033,
                    3_087_209_945,
                    3_624_080_857,
                    4_160_951_769,
                    402_855_386,
                    939_726_298,
                    1_476_597_210,
                    2_013_468_122,
                    2_550_339_034,
                    3_087_209_946,
                    3_624_080_858,
                    4_160_951_770,
                    402_855_387,
                ],
                1_794_567_897,
                28,
                1_794_567_900,
            ),
            (
                &[
                    402_855_388,
                    939_726_300,
                    1_476_597_212,
                    2_013_468_124,
                    2_550_339_036,
                    3_087_209_948,
                    3_624_080_860,
                    4_160_951_772,
                ],
                1_794_567_900,
                40,
                1_794_567_901,
            ),
            (&[4_160_951_773], 1_794_567_901, 44, 1_794_567_902),
        ],
    );
}

#[test]
fn create_guid_stops_waiting_when_the_32_bit_next_time_overflows() {
    // The sequence crosses 2038-01-19 03:14:07: the next time (a 32-bit int)
    // turns negative, nothing waits any more and the same second repeats.
    check_sequence(
        2_147_483_640,
        [
            (&[218_963_320], 2_147_483_640, 0, 2_147_483_641),
            (&[3_977_059_705], 2_147_483_641, 4, 2_147_483_642),
            (&[1_829_576_058], 2_147_483_642, 8, 2_147_483_643),
            (&[3_440_188_795], 2_147_483_643, 12, 2_147_483_644),
            (&[218_963_324], 2_147_483_644, 16, 2_147_483_645),
            (
                &[
                    218_963_325,
                    755_834_237,
                    1_292_705_149,
                    1_829_576_061,
                    2_366_446_973,
                    2_903_317_885,
                    3_440_188_797,
                    3_977_059_709,
                    218_963_326,
                    755_834_238,
                ],
                2_147_483_645,
                20,
                2_147_483_647,
            ),
            (&[], 2_147_483_645, 20, 2_147_483_647),
            (
                &[
                    218_963_327,
                    755_834_239,
                    1_292_705_151,
                    1_829_576_063,
                    2_366_446_975,
                    2_903_317_887,
                    3_440_188_799,
                    3_977_059_711,
                    218_963_328,
                    755_834_240,
                    1_292_705_152,
                    1_829_576_064,
                    2_366_446_976,
                    2_903_317_888,
                    3_440_188_800,
                    3_977_059_712,
                    218_963_329,
                ],
                2_147_483_647,
                28,
                -2_147_483_646,
            ),
            (
                &[
                    218_963_327,
                    755_834_239,
                    1_292_705_151,
                    1_829_576_063,
                    2_366_446_975,
                    2_903_317_887,
                    3_440_188_799,
                    3_977_059_711,
                ],
                2_147_483_647,
                28,
                -2_147_483_648,
            ),
            (&[3_977_059_711], 2_147_483_647, 28, -2_147_483_648),
        ],
    );
    // Year 2100: never a sleep.
    check_sequence(
        4_102_444_790,
        [
            (&[26_354_422], 4_102_444_790, 0, -192_522_505),
            (&[3_784_450_806], 4_102_444_790, 0, -192_522_505),
            (&[1_636_967_158], 4_102_444_790, 0, -192_522_505),
            (&[3_247_579_894], 4_102_444_790, 0, -192_522_505),
            (&[26_354_422], 4_102_444_790, 0, -192_522_505),
            (
                &[
                    26_354_422,
                    563_225_334,
                    1_100_096_246,
                    1_636_967_158,
                    2_173_838_070,
                    2_710_708_982,
                    3_247_579_894,
                    3_784_450_806,
                    26_354_423,
                    563_225_335,
                ],
                4_102_444_790,
                0,
                -192_522_504,
            ),
            (&[], 4_102_444_790, 0, -192_522_504),
            (
                &[
                    26_354_422,
                    563_225_334,
                    1_100_096_246,
                    1_636_967_158,
                    2_173_838_070,
                    2_710_708_982,
                    3_247_579_894,
                    3_784_450_806,
                    26_354_423,
                    563_225_335,
                    1_100_096_247,
                    1_636_967_159,
                    2_173_838_071,
                    2_710_708_983,
                    3_247_579_895,
                    3_784_450_807,
                    26_354_424,
                ],
                4_102_444_790,
                0,
                -192_522_503,
            ),
            (
                &[
                    26_354_422,
                    563_225_334,
                    1_100_096_246,
                    1_636_967_158,
                    2_173_838_070,
                    2_710_708_982,
                    3_247_579_894,
                    3_784_450_806,
                ],
                4_102_444_790,
                0,
                -192_522_505,
            ),
            (&[3_784_450_806], 4_102_444_790, 0, -192_522_505),
        ],
    );
}

#[test]
fn add_library_ignores_duplicates_and_orders_by_path() {
    // Original: AddLibrary(a), (a), (B), (a again, another string), (B)
    // returned 0 1 0 1 1 and EnumerateLibraries counted 2.
    let mut com = COM::new();
    let results = ["/Plugins/a.dylib", "/Plugins/a.dylib", "/Plugins/B.dylib", "/Plugins/a.dylib", "/Plugins/B.dylib"]
        .map(|p| com.add_library(p));
    assert_eq!(results, [false, true, false, true, true]);
    // The set is ordered by the path bytes.
    assert_eq!(com.libraries().collect::<Vec<_>>(), ["/Plugins/B.dylib", "/Plugins/a.dylib"]);
}

struct Tagged(u32);

impl Object for Tagged {
    crate::interfaces! { Tagged { dyn Object } }
}

/// The `Tagged` value of an object `GetClassObject` handed out (a boxed one holds its `Rc`).
fn tag(obj: &dyn Object) -> u32 {
    let rc = shared_rc(obj).expect("the director's box");
    (&*rc as &dyn std::any::Any).downcast_ref::<Tagged>().unwrap().0
}

#[test]
fn add_cls_keeps_the_first_factory_of_a_clsid() {
    // Adding a class whose CLSID is already registered returns early and leaves the map unchanged.
    let mut com = COM::new();
    com.register_class(0x77, || Box::new(Tagged(1)));
    com.register_class(0x77, || Box::new(Tagged(2)));
    let obj = com.get_class_object(0x77, crate::object::IID_OBJECT).unwrap();
    assert_eq!(tag(&*obj), 1);
    // A child director is asked before the director's own classes.
    let mut child = COMDllDirector::new();
    child.add_class(0x77, || Box::new(Tagged(3)));
    com.root_director_mut().add_director(child);
    let obj = com.get_class_object(0x77, crate::object::IID_OBJECT).unwrap();
    assert_eq!(tag(&*obj), 3);
}

thread_local! {
    static MADE: std::cell::RefCell<Vec<std::rc::Rc<dyn Object>>> = const { std::cell::RefCell::new(Vec::new()) };
}
fn make_tagged_rc() -> std::rc::Rc<dyn Object> {
    let rc: std::rc::Rc<dyn Object> = std::rc::Rc::new(Tagged(9));
    MADE.with(|m| m.borrow_mut().push(rc.clone()));
    rc
}

/// Behaviour: an `Rc` factory entry is a type-1 `AddCls` entry: the first entry wins, the object is asked for the IID, and a refusal triggers `AddRef` and Release and answers false. The typed path hands out the very `Rc` the factory made, and the untyped path a box over it.
/// For type 1 the function is called, then the interface lookup is made; on false, `AddRef` and Release run before returning false.
#[test]
fn rc_factories_are_type_one_entries() {
    let mut com = COM::new();
    com.root_director_mut().add_classes(&[ComClass::new(0x88, make_tagged_rc)]);
    com.register_class(0x88, || Box::new(Tagged(1)));
    let rc = com.get_class_object_rc(0x88, crate::object::IID_OBJECT).expect("Object");
    let made = MADE.with(|m| m.borrow().last().cloned()).unwrap();
    assert!(std::rc::Rc::ptr_eq(&rc, &made), "the factory's own Rc, not a copy");
    let boxed = com.get_class_object(0x88, crate::object::IID_OBJECT).expect("the untyped path");
    assert_eq!(tag(&*boxed), 9);
    assert!(com.get_class_object_rc(0x88, 0x1234).is_none(), "the IID is refused");
    assert_eq!(MADE.with(|m| m.borrow().len()), 3, "one object per call, refused ones too");
    // a boxed entry on the typed path moves into an Rc
    com.register_class(0x89, || Box::new(Tagged(4)));
    assert!(com.get_class_object_rc(0x89, crate::object::IID_OBJECT).is_some());
}

#[test]
fn can_unload_now_is_true_whenever_the_director_is_referenced() {
    // CanUnloadNow: a non-zero reference count answers true at once; otherwise the children are asked.
    let mut parent = COMDllDirector::new();
    let child = COMDllDirector::new();
    assert_eq!(child.add_ref(), 1);
    parent.add_director(child);
    assert!(parent.can_unload_now());
    assert_eq!(parent.add_ref(), 1);
    assert!(parent.can_unload_now());
    assert_eq!(parent.remove_ref(), 0);
    assert_eq!(parent.remove_ref(), 0, "RemoveRef stays at 0");
    assert!(parent.can_unload_now());
}

#[test]
fn service_constants_match_decompile() {
    assert_eq!(COM_SERVICE_ID, 0xA3CD_8DB3);
    assert_eq!(COM_DIRECTOR_ID.cast_signed(), -1_546_987_622);
}

#[test]
fn test_unknown_clsid_returns_none() {
    let com = COM::new();
    assert!(com.get_class_object(0x12345, crate::object::IID_OBJECT).is_none());
}
