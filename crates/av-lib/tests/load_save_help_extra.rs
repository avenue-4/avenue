//! Behaviour of the save-game helpers in `load_save_help_extra`: the city serial number arithmetic, the save path
//! naming with collision suffixes, the writable attribute, copying a record to a file (create, keep, truncate and
//! clean-up rules), the app load/save version probe, closing a save game, and the variant writer on plain streams.

use std::cell::{Cell, RefCell};
use std::ffi::c_void;

use av_iface::{EngineString, PersistResourceKey};
use av_lib::load_save_help_extra::*;
use av_lib::property::VariantCom;
use framework::random::Random;
use persist::iface::FakePersistDBSegment;

use crate::mem_stream::MemStream;

/// A fresh, empty directory for one test, with a trailing separator as the save-path helpers expect.
fn temp_dir(tag: &str) -> String {
    let d = std::env::temp_dir().join(format!("sc4lib_lshe_{tag}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    format!("{}/", d.display())
}

// --- City serial numbers ----------------------------------------------------------------------

/// The serial is the seconds since the base shifted left four bits, with the low nibble of one generator draw.
#[test]
fn city_serial_combines_elapsed_seconds_and_a_random_nibble() {
    for seed in [1u32, 2, 77, 123_456] {
        let mut rng = Random::new(seed);
        let serial = city_serial_number(1_000_100, 1_000_000, &mut rng);
        let mut same = Random::new(seed);
        let nibble = same.random_uint32_uniform_raw() & 0xf;
        assert_eq!(serial, (100 << 4) | nibble, "seed {seed}");
        assert_eq!(serial >> 4, 100);
        assert_eq!(rng.random_uint32_uniform_raw(), same.random_uint32_uniform_raw(), "exactly one draw is used");
    }
}

/// The elapsed time wraps: a time before the base gives a huge unsigned difference, and the top four bits of the
/// difference are shifted out.
#[test]
fn city_serial_wraps_and_drops_the_top_bits() {
    let draw = |seed| Random::new(seed).random_uint32_uniform_raw() & 0xf;
    assert_eq!(city_serial_number(5, 6, &mut Random::new(3)), 0xffff_fff0 | draw(3));
    assert_eq!(city_serial_number(0x1000_0001, 0, &mut Random::new(4)), 0x10 | draw(4));
    assert_eq!(city_serial_number(7, 7, &mut Random::new(5)), draw(5));
}

/// Version range constants: 62 through 66 are accepted.
#[test]
fn save_game_version_window() {
    let accepted: Vec<u32> =
        (0..100).filter(|v: &u32| v.wrapping_sub(SAVE_GAME_VERSION_MIN) < SAVE_GAME_VERSION_SPAN).collect();
    assert_eq!(accepted, [62, 63, 64, 65, 66]);
    assert!(accepted.contains(&APP_LOAD_SAVE_VERSION_NO_RECORD));
}

// --- Save paths -------------------------------------------------------------------------------

fn save_path(dir: &str, name: &str) -> String {
    let mut out = EngineString::new();
    create_save_path_for_city_in(&EngineString::from_str(dir), &EngineString::from_str(name), 0, &mut out);
    out.as_str().to_owned()
}

/// A free name is `City - <name>.sc4` inside the directory.
#[test]
fn save_path_for_a_new_city() {
    let dir = temp_dir("new");
    assert_eq!(save_path(&dir, "Springfield"), format!("{dir}City - Springfield.sc4"));
    let _ = std::fs::remove_dir_all(&dir);
}

/// Existing saves push the name to ` (2)`, ` (3)`, ... inserted before the extension.
#[test]
fn save_path_skips_existing_files() {
    let dir = temp_dir("taken");
    std::fs::write(format!("{dir}City - Springfield.sc4"), b"x").unwrap();
    assert_eq!(save_path(&dir, "Springfield"), format!("{dir}City - Springfield (2).sc4"));
    std::fs::write(format!("{dir}City - Springfield (2).sc4"), b"x").unwrap();
    std::fs::write(format!("{dir}City - Springfield (3).sc4"), b"x").unwrap();
    assert_eq!(save_path(&dir, "Springfield"), format!("{dir}City - Springfield (4).sc4"));
    assert_eq!(save_path(&dir, "Shelbyville"), format!("{dir}City - Shelbyville.sc4"));
    let _ = std::fs::remove_dir_all(&dir);
}

/// Runs of spaces in the name collapse to one; a single space before the extension stays.
#[test]
fn save_path_collapses_double_spaces() {
    let dir = temp_dir("spaces");
    assert_eq!(save_path(&dir, "New   York"), format!("{dir}City - New York.sc4"));
    assert_eq!(save_path(&dir, "Port "), format!("{dir}City - Port .sc4"));
    let _ = std::fs::remove_dir_all(&dir);
}

// --- Writable attribute -----------------------------------------------------------------------

/// A read-only file reports not writable until the attribute is set, which leaves it owner read/write; a missing file
/// is never writable.
#[cfg(unix)]
#[test]
fn writable_attribute_round_trip() {
    use std::os::unix::fs::PermissionsExt;
    let dir = temp_dir("attr");
    let path = format!("{dir}save.sc4");
    std::fs::write(&path, b"x").unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o444)).unwrap();
    assert!(!file_get_attribute_writable(&path));
    file_set_attribute_writable(&path);
    assert!(file_get_attribute_writable(&path));
    assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
    assert!(!file_get_attribute_writable(&format!("{dir}missing.sc4")));
    let _ = std::fs::remove_dir_all(&dir);
}

// --- A segment with at most one record --------------------------------------------------------

/// A save segment holding at most one record. Reads can be made to fail, and the presence probe answers a fixed value.
struct OneRecord {
    key: PersistResourceKey,
    data: Option<Vec<u8>>,
    fail_read: bool,
    probe: u32,
    open: Cell<bool>,
    calls: RefCell<Vec<&'static str>>,
}

impl OneRecord {
    fn new(data: Option<&[u8]>) -> Self {
        Self {
            key: PersistResourceKey { type_id: 1, group_id: 2, instance_id: 3 },
            data: data.map(<[u8]>::to_vec),
            fail_read: false,
            probe: 0,
            open: Cell::new(true),
            calls: RefCell::default(),
        }
    }
    fn holds(&self, k: &PersistResourceKey) -> Option<&[u8]> {
        let same =
            (k.type_id, k.group_id, k.instance_id) == (self.key.type_id, self.key.group_id, self.key.instance_id);
        self.data.as_deref().filter(|_| same)
    }
}

impl framework::Object for OneRecord {}

impl FakePersistDBSegment for OneRecord {
    fn get_record_size(&self, k: &PersistResourceKey) -> u32 {
        self.holds(k).map_or(u32::MAX, |d| d.len() as u32)
    }
    fn read_record(&self, k: &PersistResourceKey, buf: *mut c_void, size: &mut u32) -> u32 {
        let Some(d) = self.holds(k).filter(|_| !self.fail_read) else { return u32::MAX };
        let n = (*size as usize).min(d.len());
        // SAFETY: the callers pass a buffer of at least `*size` bytes.
        unsafe { std::ptr::copy_nonoverlapping(d.as_ptr(), buf.cast::<u8>(), n) };
        *size = n as u32;
        n as u32
    }
    fn test_for_record(&self, _k: &PersistResourceKey) -> u32 {
        self.probe
    }
    fn is_open(&self) -> bool {
        self.open.get()
    }
    fn close(&self) -> u32 {
        self.calls.borrow_mut().push("close");
        self.open.set(false);
        1
    }
    fn shutdown(&self) -> bool {
        self.calls.borrow_mut().push("shutdown");
        true
    }
}

fn copy(seg: &OneRecord, path: &str) -> u32 {
    read_binary_record(seg, &seg.key, &EngineString::from_str(path))
}

/// A record copied to a new file: the file holds exactly the record and the size is returned.
#[test]
fn binary_record_is_copied_to_a_new_file() {
    let dir = temp_dir("bin_new");
    let path = format!("{dir}out.bin");
    assert_eq!(copy(&OneRecord::new(Some(b"record bytes")), &path), 12);
    assert_eq!(std::fs::read(&path).unwrap(), b"record bytes");
    let _ = std::fs::remove_dir_all(&dir);
}

/// An existing longer file is truncated to the record after a good read.
#[test]
fn binary_record_truncates_an_existing_file_after_a_good_read() {
    let dir = temp_dir("bin_trunc");
    let path = format!("{dir}out.bin");
    std::fs::write(&path, b"a much longer previous file").unwrap();
    assert_eq!(copy(&OneRecord::new(Some(b"new")), &path), 3);
    assert_eq!(std::fs::read(&path).unwrap(), b"new");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Without the record an existing file keeps its contents, and a file that did not exist is not left behind.
#[test]
fn missing_record_keeps_existing_files_and_removes_new_ones() {
    let dir = temp_dir("bin_missing");
    let kept = format!("{dir}kept.bin");
    std::fs::write(&kept, b"keep me").unwrap();
    assert_eq!(copy(&OneRecord::new(None), &kept), u32::MAX);
    assert_eq!(std::fs::read(&kept).unwrap(), b"keep me");

    let fresh = format!("{dir}fresh.bin");
    assert_eq!(copy(&OneRecord::new(None), &fresh), u32::MAX);
    assert!(!std::path::Path::new(&fresh).exists());
    let _ = std::fs::remove_dir_all(&dir);
}

/// A failed read is treated like a missing record: the existing file is untouched and a new one removed.
#[test]
fn failed_read_keeps_existing_files_and_removes_new_ones() {
    let dir = temp_dir("bin_fail");
    let mut seg = OneRecord::new(Some(b"data"));
    seg.fail_read = true;
    let kept = format!("{dir}kept.bin");
    std::fs::write(&kept, b"old").unwrap();
    assert_eq!(copy(&seg, &kept), u32::MAX);
    assert_eq!(std::fs::read(&kept).unwrap(), b"old");
    let fresh = format!("{dir}fresh.bin");
    assert_eq!(copy(&seg, &fresh), u32::MAX);
    assert!(!std::path::Path::new(&fresh).exists());
    let _ = std::fs::remove_dir_all(&dir);
}

/// An empty record still truncates an existing file and returns 0.
#[test]
fn empty_record_empties_the_file() {
    let dir = temp_dir("bin_empty");
    let path = format!("{dir}out.bin");
    std::fs::write(&path, b"old").unwrap();
    assert_eq!(copy(&OneRecord::new(Some(b"")), &path), 0);
    assert_eq!(std::fs::read(&path).unwrap(), b"");
    let _ = std::fs::remove_dir_all(&dir);
}

// --- Version probe and closing ----------------------------------------------------------------

fn version_segment(data: Option<&[u8]>, probe: u32) -> OneRecord {
    let (type_id, group_id, instance_id) = APP_LOAD_SAVE_VERSION_KEY;
    OneRecord { key: PersistResourceKey { type_id, group_id, instance_id }, probe, ..OneRecord::new(data) }
}

/// A readable version record is returned as is.
#[test]
fn app_version_is_read_from_its_record() {
    assert_eq!(read_app_load_save_version(&version_segment(Some(&64u32.to_le_bytes()), 0)), 64);
}

/// When the version cannot be read the probe decides: a present record gives 0, an absent one gives 66. Only the
/// probe's low byte counts, so 0x100 reads as absent.
#[test]
fn unreadable_app_version_falls_back_on_the_probe() {
    let mut seg = version_segment(Some(&64u32.to_le_bytes()), 1);
    seg.fail_read = true;
    assert_eq!(read_app_load_save_version(&seg), 0);
    assert_eq!(read_app_load_save_version(&version_segment(None, 0)), APP_LOAD_SAVE_VERSION_NO_RECORD);
    assert_eq!(read_app_load_save_version(&version_segment(None, 0x100)), 66);
}

/// Closing a save game closes and shuts down an open segment; a closed segment is left alone.
#[test]
fn closing_a_save_game() {
    let seg = OneRecord::new(None);
    assert!(close_save_game(&seg));
    assert_eq!(*seg.calls.borrow(), ["close", "shutdown"]);
    assert!(!close_save_game(&seg));
    assert_eq!(seg.calls.borrow().len(), 2);
}

/// The variant writer only writes through a segment stream: a plain stream receives nothing.
#[test]
fn variant_writer_ignores_plain_streams() {
    let s = MemStream::new();
    let v = VariantCom::new();
    av_iface::VariantInterface::set_val_uint32(&v, 5);
    write_variant(&s, &v);
    assert!(s.bytes().is_empty());
}
