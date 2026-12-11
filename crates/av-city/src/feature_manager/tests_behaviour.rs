//! Behaviour of the feature manager: the feature-id set and the installed expansion-pack mask that
//! static initialisation builds from the expansion feature records, the INI rules those records
//! are read with, the numeric key parser, and the manager's init, shutdown and query faces.

use super::*;
use av_api::iface::{PersistResourceManagerInterface, SegmentRef};
use std::cell::RefCell;
use std::collections::HashMap;

/// Puts the thread's feature statics back to their boot state.
fn reset() {
    STATIC_INITIALIZED.set(false);
    THREAD_STATE.with(|tls| {
        tls.eps_installed.set(0);
        tls.feature_set.borrow_mut().clear();
        tls.pending_shutdown.set(false);
    });
}

fn set_mask(mask: u32) {
    THREAD_STATE.with(|tls| tls.eps_installed.set(mask));
}

fn features() -> Vec<u32> {
    FeatureManager::enabled_features()
}

/// A resource manager that answers `get_resource_data` from a map and records every key asked.
#[derive(Default)]
struct Records {
    data: HashMap<u32, Vec<u8>>,
    asked: RefCell<Vec<ResourceKey>>,
}

impl PersistResourceManagerInterface for Records {
    fn get_resource_data(&self, key: &ResourceKey) -> Option<Vec<u8>> {
        self.asked.borrow_mut().push(*key);
        if key.type_id != 0 || key.group_id != FEATURE_GROUP {
            return None;
        }
        self.data.get(&key.instance_id).cloned()
    }
    fn test_for_key(&self, _key: &ResourceKey) -> bool {
        unreachable!("static init only reads record data")
    }
    fn get_resource_key_list(&self, _type_id: Option<u32>) -> Vec<ResourceKey> {
        unreachable!("static init only reads record data")
    }
    fn register_object_factory(
        &self,
        _clsid: u32,
        _type_id: u32,
        _factory: Option<&Rc<dyn persist::iface::PersistResourceFactory>>,
    ) -> bool {
        unreachable!("static init only reads record data")
    }
    fn find_object_factory(&self, _type_id: u32) -> Option<u32> {
        unreachable!("static init only reads record data")
    }
    fn register_db_segment(&self, _seg: SegmentRef) -> bool {
        unreachable!("static init only reads record data")
    }
    fn register_db_segment_back(&self, _seg: SegmentRef) -> bool {
        unreachable!("static init only reads record data")
    }
    fn unregister_db_segment(&self, _seg: &SegmentRef) -> bool {
        unreachable!("static init only reads record data")
    }
    fn get_segment_count(&self) -> u32 {
        unreachable!("static init only reads record data")
    }
    fn get_segment_by_index(&self, _i: u32) -> Option<SegmentRef> {
        unreachable!("static init only reads record data")
    }
    fn force_garbage_collection(&self) -> bool {
        unreachable!("static init only reads record data")
    }
}

/// The app's static functions, of which static init only reaches `rm()`.
struct Statics(Rc<Records>);

macro_rules! unused_statics {
    ($($name:ident($($a:ty),*) -> $r:ty;)*) => {
        $(fn $name(&self, $(_: $a),*) -> $r { unreachable!(concat!("static init never calls ", stringify!($name))) })*
    };
}

impl av_api::app::AppStaticsInterface for Statics {
    fn rm(&self) -> Option<Rc<dyn PersistResourceManagerInterface>> {
        Some(self.0.clone())
    }
    fn create_window_from_script_key(
        &self,
        _key: &ResourceKey,
        _parent: &av_win::WinRef,
        _id: u32,
    ) -> Option<av_win::WinRef> {
        unreachable!()
    }
    fn create_window_from_script_opt(
        &self,
        _key: &ResourceKey,
        _parent: Option<&av_win::WinRef>,
        _id: u32,
    ) -> Option<av_win::WinRef> {
        unreachable!()
    }
    fn create_window_from_script_iid(
        &self,
        _key: &ResourceKey,
        _parent: &av_win::WinRef,
        _id: u32,
        _iid: u32,
    ) -> Option<av_win::WinRef> {
        unreachable!()
    }
    fn create_window_from_script_instance(
        &self,
        _instance: u32,
        _parent: &av_win::WinRef,
        _id: u32,
        _iid: u32,
    ) -> Option<av_win::WinRef> {
        unreachable!()
    }
    fn cmd_line_is_switch_present(&self, _args: &[String], _name: &str, _value: &mut Vec<u8>, _quotes: bool) -> bool {
        unreachable!()
    }
    unused_statics! {
        sl_string_load(u32, u32, bool) -> Option<String>;
        sl_buffer_load_path(&str) -> Option<Rc<dyn av_api::BufferInterface>>;
        sl_buffer_load(u32, u32, u32) -> Option<Rc<dyn av_win::draw::BufferInterface>>;
        sl_buffer_load_key(u32, u32, u32) -> Option<Rc<dyn av_api::BufferInterface>>;
        regions_directory() -> Option<String>;
        win_app() -> Option<Rc<dyn av_api::WinAppInterface>>;
        preferences() -> Option<Rc<av_api::Preferences>>;
        load_string(u32, u32) -> Option<String>;
        sl_string(u32, u32) -> Option<String>;
        gs() -> Option<Rc<dyn av_win::draw::GraphicSystemInterface>>;
        do_scripted_modal_dialog(u32, u32) -> u32;
        load_key_accelerator(u32) -> Option<Rc<dyn av_win::key_accelerator::WinKeyAcceleratorInterface>>;
        compose_3d(framework::math::Rect) -> ();
        new_gimex_factory() -> Rc<dyn av_api::gz::GimexFactoryInterface>;
        win_app_current_screen() -> Option<av_win::WinRef>;
    }
}

/// A World whose app statics answer `rm()` with the given records (pack index -> INI bytes).
fn world_with_records(records: &[(u32, &[u8])]) -> (av_testkit::World, Rc<Records>) {
    let world = av_testkit::World::builder().build();
    let mut r = Records::default();
    for &(pack_index, bytes) in records {
        r.data.insert(FEATURE_INSTANCE_BASE + pack_index, bytes.to_vec());
    }
    let r = Rc::new(r);
    av_api::prelude::ctx().set_app_statics(Some(Rc::new(Statics(r.clone()))));
    (world, r)
}

/// Behaviour: plain digit strings parse as decimal; the empty string is 0.
/// Why: feature ids in the records are mostly written in decimal.
#[test]
fn key_parser_reads_decimal() {
    assert_eq!(convert_to_uint_ptr_a("123"), 123);
    assert_eq!(convert_to_uint_ptr_a("0"), 0);
    assert_eq!(convert_to_uint_ptr_a(""), 0);
    assert_eq!(convert_to_uint_ptr_a("4294967295"), 0xffff_ffff);
    assert_eq!(convert_to_uint_ptr_a("007"), 7);
}

/// Behaviour: a `0x`/`0X` prefix selects base 16, case-insensitively; a bare prefix reads 0.
/// Why: the original converts with `strtoul` in base 16 when the prefix is present.
#[test]
fn key_parser_reads_hex_prefix() {
    assert_eq!(convert_to_uint_ptr_a("0x1F"), 31);
    assert_eq!(convert_to_uint_ptr_a("0X1f"), 31);
    assert_eq!(convert_to_uint_ptr_a("0xffffffff"), 0xffff_ffff);
    assert_eq!(convert_to_uint_ptr_a("0x"), 0);
    assert_eq!(convert_to_uint_ptr_a("0xg1"), 0);
}

/// Behaviour: without a prefix, a hex letter before the first non-digit switches to base 16; a non-hex letter keeps base 10 and stops the number.
/// Why: the original's converter guesses the base from the leading run of characters.
#[test]
fn key_parser_guesses_base_from_hex_letters() {
    assert_eq!(convert_to_uint_ptr_a("ff"), 0xff);
    assert_eq!(convert_to_uint_ptr_a("1a2b"), 0x1a2b);
    assert_eq!(convert_to_uint_ptr_a("9e"), 0x9e);
    assert_eq!(convert_to_uint_ptr_a("12g4"), 12);
    assert_eq!(convert_to_uint_ptr_a("12 ab"), 12, "the space ends the base scan before the letters");
}

/// Behaviour: leading whitespace and signs are accepted as `strtoul` does; a minus negates the magnitude modulo 2^64; a leading space hides hex letters from the base guess.
/// Why: the converter hands the string to `strtoul` after guessing the base.
#[test]
fn key_parser_handles_space_and_sign() {
    assert_eq!(convert_to_uint_ptr_a(" 42"), 42);
    assert_eq!(convert_to_uint_ptr_a("\t7"), 7);
    assert_eq!(convert_to_uint_ptr_a("+7"), 7);
    assert_eq!(convert_to_uint_ptr_a("-1"), u64::MAX);
    assert_eq!(convert_to_uint_ptr_a("-2"), u64::MAX - 1);
    assert_eq!(convert_to_uint_ptr_a(" ff"), 0, "base 10 is guessed, so 'f' is not a digit");
    assert_eq!(convert_to_uint_ptr_a("abc"), 0xabc);
}

/// Behaviour: a number too large for 64 bits saturates to `u64::MAX`, also when negated.
/// Why: `strtoul` reports `ULONG_MAX` on overflow.
#[test]
fn key_parser_saturates_on_overflow() {
    assert_eq!(convert_to_uint_ptr_a("99999999999999999999999"), u64::MAX);
    assert_eq!(convert_to_uint_ptr_a("0x1ffffffffffffffff"), u64::MAX);
    assert_eq!(convert_to_uint_ptr_a("-99999999999999999999999"), u64::MAX);
    assert_eq!(convert_to_uint_ptr_a("18446744073709551615"), u64::MAX);
}

/// Behaviour: only the requested section's `key=value` pairs come back, in file order, trimmed; comments, blank lines, empty keys and lines without `=` are skipped.
/// Why: the expansion records list their switches under `[Features]` among other sections.
#[test]
fn ini_reader_keeps_only_the_section_in_order() {
    let text = "; leading comment\n[Other]\n1=on\n\n[FEATURES]\n  0x2 = on  \n# hash comment\n3=off\n=orphan\nnoequals\n7=a=b\n[Next]\n5=on\n";
    let got = ini_section_entries(text, "Features");
    let want: Vec<(String, String)> =
        [("0x2", "on"), ("3", "off"), ("7", "a=b")].iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
    assert_eq!(got, want);
    assert_eq!(ini_section_entries(text, "features"), want, "the section name is matched case-insensitively");
    assert_eq!(ini_section_entries(text, "next"), vec![("5".to_string(), "on".to_string())]);
}

/// Behaviour: keys before any header, an unterminated header, CRLF endings and a missing section are all handled.
/// Why: a header without `]` keeps the current section, so what follows it still belongs there.
#[test]
fn ini_reader_edge_cases() {
    assert!(ini_section_entries("1=on\n2=on\n", "Features").is_empty(), "keys before a header have no section");
    assert_eq!(ini_section_entries("1=on\n", "").len(), 1, "they match the empty section name");
    let text = "[Features]\r\n1=on\r\n[broken\r\n2=on\r\n";
    let got: Vec<String> = ini_section_entries(text, "Features").into_iter().map(|(k, _)| k).collect();
    assert_eq!(got, ["1", "2"]);
    assert!(ini_section_entries("", "Features").is_empty());
    assert!(ini_section_entries("[A]\nx=1\n", "Features").is_empty());
}

/// Behaviour: a value of `off` in any case removes the id; any other value, even `0` or empty, adds it.
/// Why: the original compares the lowercased value with "off" only.
#[test]
fn enable_features_only_off_disables() {
    reset();
    for v in ["on", "0", "", "false", "disabled", "off "] {
        enable_features("10", v);
        assert_eq!(features(), [10], "value {v:?} enables");
        enable_features("10", "off");
        assert!(features().is_empty());
    }
    for v in ["OFF", "Off", "oFf"] {
        enable_features("0x20", "on");
        enable_features("32", v);
        assert!(features().is_empty(), "value {v:?} disables");
    }
    enable_features("5", "off");
    assert!(features().is_empty(), "disabling an absent id is harmless");
}

/// Behaviour: the feature id is the low 32 bits of the parsed key.
/// Why: the converter returns a pointer-sized value that the set stores as u32.
#[test]
fn enable_features_truncates_ids_to_32_bits() {
    reset();
    enable_features("0x100000005", "on");
    enable_features("-1", "on");
    assert_eq!(features(), [5, u32::MAX]);
}

/// Behaviour: a new manager is not initialised; init sets the flag and runs static init once; a second init is a no-op.
/// Why: the app calls init during startup and may call it again.
#[test]
fn init_runs_static_init_once() {
    reset();
    let _world = av_testkit::World::builder().build();
    let m = FeatureManager::new();
    assert!(!m.initialized.get());
    assert!(m.init());
    assert!(m.initialized.get());
    assert!(STATIC_INITIALIZED.get());
    assert!(take_pending_shutdown_callback().is_some(), "static init queued its shutdown callback");
    enable_features("9", "on");
    assert!(m.init());
    assert_eq!(features(), [9], "the second init did not re-run static init");
}

/// Behaviour: shutdown only clears the manager's flag; the shared feature set and pack mask stay.
/// Why: the statics belong to every instance and are torn down by the app's shutdown callback.
#[test]
fn shutdown_keeps_the_statics() {
    reset();
    let _world = av_testkit::World::builder().build();
    let m = FeatureManager::new();
    m.init();
    enable_features("3", "on");
    set_mask(0b10);
    assert!(m.shutdown());
    assert!(!m.initialized.get());
    assert!(m.is_feature_enabled(3));
    assert!(m.is_expansion_pack_installed(2));
    assert!(m.shutdown(), "shutdown twice is harmless");
}

/// Behaviour: static init clears any earlier set before reading; a second static init leaves the set alone.
/// Why: the statics are rebuilt only on the first call after a static shutdown.
#[test]
fn static_init_clears_once_then_is_idempotent() {
    reset();
    let _world = av_testkit::World::builder().build();
    enable_features("99", "on");
    set_mask(0xff);
    assert!(FeatureManager::static_init());
    assert!(features().is_empty());
    assert_eq!(FeatureManager::expansion_mask(), 0, "no resource manager: no pack is installed");
    enable_features("1", "on");
    assert!(FeatureManager::static_init());
    assert_eq!(features(), [1]);
}

/// Behaviour: static shutdown clears the mask and set and allows a new static init; without a prior init it does nothing.
/// Why: the shutdown is guarded by the same once-flag as init.
#[test]
fn static_shutdown_resets_only_after_init() {
    reset();
    let _world = av_testkit::World::builder().build();
    enable_features("4", "on");
    set_mask(1);
    assert!(FeatureManager::static_shutdown());
    assert_eq!((features(), FeatureManager::expansion_mask()), (vec![4], 1), "not initialised: untouched");
    FeatureManager::static_init();
    enable_features("4", "on");
    set_mask(1);
    assert!(FeatureManager::static_shutdown());
    assert!(!STATIC_INITIALIZED.get());
    assert_eq!((features(), FeatureManager::expansion_mask()), (vec![], 0));
}

/// Behaviour: pack n is bit n-1 of the mask, with the shift wrapping modulo 32 (pack 0 reads bit 31, pack 33 reads bit 0).
/// Why: the original shifts by `n - 1` with the x86 shift, which masks the count.
#[test]
fn expansion_pack_bits_wrap_modulo_32() {
    reset();
    let m = FeatureManager::new();
    set_mask(0b101);
    assert!(m.is_expansion_pack_installed(1));
    assert!(!m.is_expansion_pack_installed(2));
    assert!(m.is_expansion_pack_installed(3));
    assert!(m.is_expansion_pack_installed(33));
    assert!(!m.is_expansion_pack_installed(0));
    set_mask(1 << 31);
    assert!(m.is_expansion_pack_installed(32));
    assert!(m.is_expansion_pack_installed(0));
    assert!(!m.is_expansion_pack_installed(1));
}

/// Behaviour: the current pack is the highest installed one (1..=32), or 0 when none is.
/// Why: the original scans from 32 down and stops at the first installed pack.
#[test]
fn current_expansion_pack_is_the_highest_bit() {
    reset();
    let m = FeatureManager::new();
    for (mask, want) in [(0, 0), (1, 1), (0b101, 3), (0b1000_0001, 8), (1 << 31, 32), (u32::MAX, 32)] {
        set_mask(mask);
        assert_eq!(m.get_current_expansion_pack(), want, "mask {mask:#x}");
    }
}

/// Behaviour: the interface face casts the signed pack number to unsigned (-1 reads bit 30) and returns the current pack as i32.
/// Why: the COM interface passes `int` while the implementation works on unsigned values.
#[test]
fn interface_face_casts_pack_numbers() {
    reset();
    let m = FeatureManager::new();
    let face: &dyn FeatureManagerInterface = &*m;
    set_mask(1 << 30);
    assert!(face.is_expansion_pack_installed(-1));
    assert!(face.is_expansion_pack_installed(31));
    assert!(!face.is_expansion_pack_installed(1));
    assert_eq!(face.get_current_expansion_pack(), 31);
    enable_features("77", "on");
    assert!(face.is_feature_enabled(77) && !face.is_feature_enabled(78));
}

/// Behaviour: the shutdown callback is handed out exactly once after static init, and running it performs the static shutdown.
/// Why: the app registers it once and calls it at exit.
#[test]
fn pending_shutdown_callback_is_taken_once() {
    reset();
    let _world = av_testkit::World::builder().build();
    assert!(take_pending_shutdown_callback().is_none(), "nothing pending before static init");
    FeatureManager::static_init();
    let cb = take_pending_shutdown_callback().expect("queued by static init");
    assert!(take_pending_shutdown_callback().is_none());
    set_mask(0b11);
    enable_features("8", "on");
    cb();
    assert!(!STATIC_INITIALIZED.get());
    assert_eq!((features(), FeatureManager::expansion_mask()), (vec![], 0));
}

/// Behaviour: static init asks for type 0, group 0x8a5971c5, instances base..base+31 in order; each record found sets its pack bit and applies its `[Features]` section in pack order.
/// Why: a later pack may switch off a feature an earlier pack switched on.
#[test]
fn static_init_reads_pack_records_in_order() {
    reset();
    let (_world, records) = world_with_records(&[
        (0, b"[Features]\n0x10=on\n0x20=on\n"),
        (2, b"[Other]\n0x40=on\n[features]\n16=off\n0x30=on\n"),
        (31, b"; empty pack\n"),
    ]);
    assert!(FeatureManager::static_init());
    assert_eq!(FeatureManager::expansion_mask(), 1 | 1 << 2 | 1 << 31);
    assert_eq!(features(), [0x20, 0x30]);
    let asked = records.asked.borrow();
    assert_eq!(asked.len(), 32);
    for (i, k) in asked.iter().enumerate() {
        assert_eq!((k.type_id, k.group_id, k.instance_id), (0, FEATURE_GROUP, FEATURE_INSTANCE_BASE + i as u32));
    }
    let m = FeatureManager::new();
    assert_eq!(m.get_current_expansion_pack(), 32);
    assert!(m.is_expansion_pack_installed(3) && !m.is_expansion_pack_installed(2));
}

/// Behaviour: a record with invalid UTF-8 bytes is still read; the readable lines apply.
/// Why: the records are byte INI files; the port decodes them lossily instead of failing.
#[test]
fn static_init_tolerates_invalid_utf8() {
    reset();
    let (_world, _records) = world_with_records(&[(1, b"\xff\xfe junk\n[Features]\n5=on\n")]);
    FeatureManager::static_init();
    assert_eq!(FeatureManager::expansion_mask(), 0b10);
    assert_eq!(features(), [5]);
}

/// Behaviour: the manager answers the feature-manager interface through the object lookup.
/// Why: the app fetches it by interface id when it wires the services.
#[test]
fn manager_answers_its_interface() {
    reset();
    let m = FeatureManager::new();
    let face = framework::object::role::<dyn FeatureManagerInterface, _>(&m).expect("feature manager face");
    enable_features("6", "on");
    assert!(face.is_feature_enabled(6));
}
