use av_iface::prelude::ctx;
use std::ffi::c_void;
use std::io::SeekFrom;

use framework::cast::*;
use framework::file::{AccessMode, CreateDisposition, DiskFile};
use framework::random::Random;
use std::rc::Rc;

use av_iface::{
    DBSegmentIStreamInterface, DBSegmentInterface, DBSegmentOStreamInterface, EngineString, IStream, OStream,
    PersistDBSegment, PersistResourceKey, RegionalCityInterface, Serializable, VariantInterface,
};

use crate::load_save::{AutoLoadStream, AutoSaveStream};
use crate::thread_state::THREAD_STATE;

/// Key of the app load/save version record, as read by [`read_app_load_save_version`].
pub const APP_LOAD_SAVE_VERSION_KEY: (u32, u32, u32) = (0xea3f_f4f5, 0xea3f_f506, 0xea3f_f4f5);

/// What `ReadAppLoadSaveVersion` returns when the segment has no version record (0x42).
pub const APP_LOAD_SAVE_VERSION_NO_RECORD: u32 = 66;

/// Only a segment output stream writes the variant, through its `WriteVariant` method, and is then released. Any other stream writes nothing.
pub fn write_variant(s: &dyn OStream, v: &dyn VariantInterface) {
    if let Some(seg) = s.as_db_segment_o_stream() {
        seg.write_variant(v);
    }
}

/// Reads [`APP_LOAD_SAVE_VERSION_KEY`] as a u32 (4 bytes). On a failed read (-1): 0 if the record exists (only its low byte is tested), otherwise 66.
pub fn read_app_load_save_version(seg: &dyn PersistDBSegment) -> u32 {
    let (type_id, group_id, instance_id) = APP_LOAD_SAVE_VERSION_KEY;
    let key = PersistResourceKey { type_id, group_id, instance_id };
    let mut version = 0u32;
    let mut size = 4u32;
    if seg.read_record(&key, (&raw mut version).cast::<c_void>(), &mut size) != u32::MAX {
        return version;
    }
    if seg.test_for_record(&key).trunc::<u8>() != 0 { 0 } else { APP_LOAD_SAVE_VERSION_NO_RECORD }
}

/// An open segment is closed, shut down and released (the caller's reference), and the result is true; a closed one is left alone.
pub fn close_save_game(seg: &dyn PersistDBSegment) -> bool {
    if !seg.is_open() {
        return false;
    }
    seg.close();
    seg.shutdown();
    framework::refcount::release(seg);
    true
}

/// Copies a record to a file. The file is opened for writing and created if missing, but not truncated: it is only truncated (SetLength(0)) after a good read, so an existing file keeps its contents when there is no record or the read fails. This uses `OpenAlways` (create, no truncate) rather than `CreateAlways`, which truncates on open.
/// Returns the size written or -1 (a failed open, no record, a failed read or a failed write); on -1 a file that did not exist before is removed.
pub fn read_binary_record(seg: &dyn PersistDBSegment, key: &PersistResourceKey, path: &EngineString) -> u32 {
    let path = path.as_str();
    let mut file = DiskFile::with_path(path);
    let existed = DiskFile::exists(path);
    if file.open(AccessMode::Write, CreateDisposition::OpenAlways, 1).is_err() {
        return u32::MAX;
    }
    let mut size = seg.get_record_size(key);
    if size != u32::MAX {
        // `operator new[]`: the original's buffer is uninitialized.
        let mut buf = vec![0u8; size as usize];
        size = seg.read_record(key, buf.as_mut_ptr().cast::<c_void>(), &mut size);
        if size != u32::MAX {
            let _ = file.seek(SeekFrom::Start(0));
            let _ = file.set_length(0);
            // Unlike the original game, the write stops at the end of the buffer when `size` is
            // larger than what
            // `ReadRecord` reported, rather than writing `size` bytes from the buffer regardless.
            let data = &buf[..(size as usize).min(buf.len())];
            if !matches!(file.write(data), Ok(n) if n == data.len()) {
                size = u32::MAX;
            }
        }
    }
    file.close();
    if !existed && size == u32::MAX {
        let _ = DiskFile::delete(path);
    }
    size
}

/// Finds the segment holding `key` and copies its record to `path`. Returns -1 without touching a segment when none is found; otherwise returns the result of [`read_binary_record`] on that segment.
/// The found segment's reference is released on both paths; here the `Rc` from the lookup holds that reference and is dropped at the end. The resource manager is not null-checked.
pub fn read_binary_record_by_key(key: &PersistResourceKey, path: &EngineString) -> u32 {
    let rm = ctx().rm();
    match rm.find_db_segment(key) {
        Some(seg) => read_binary_record(&*seg, key, path),
        None => u32::MAX,
    }
}

/// Type of the string records opened by [`load_string_record`].
pub const STRING_RECORD_TYPE: u32 = 0x2026_960b;

/// Opens the record of type [`STRING_RECORD_TYPE`] with the given group and instance (mode 1); if that fails, returns false.
/// Otherwise queries the record for its serial interface: with it, the string field is read into `out` and the interface is released; without it, false.
/// Either way the record is closed and released, but the segment's own `CloseRecord` is not called. The segment is not null-checked.
pub fn load_string_record(seg: &dyn PersistDBSegment, group: u32, instance: u32, out: &mut EngineString) -> bool {
    let key = PersistResourceKey { type_id: STRING_RECORD_TYPE, group_id: group, instance_id: instance };
    let Some(rec) = seg.open_record(&key, 1) else {
        return false;
    };
    let ok = match Rc::clone(&rec).as_serial_record() {
        Some(ser) => {
            let ok = ser.get_field_string(out);
            framework::refcount::release(&*ser);
            ok
        }
        None => false,
    };
    rec.close();
    framework::refcount::release(&*rec);
    ok
}

/// Timezone offset used for the city serial number. Nothing writes it, so it is always 0. Not the libc `timezone`.
pub const TIMEZONE: u32 = 0;

/// Base time for city serials: day 0 of February 2000 (January 31), midnight, local time (`framework::os::mktime`), with `tm_wday` 1, `tm_yday` 1 and `tm_isdst` 1; truncated to int.
pub fn city_serial_base() -> u32 {
    let mut tm = framework::os::Tm { sec: 0, min: 0, hour: 0, mday: 0, mon: 1, year: 100, wday: 1, yday: 1, isdst: 1 };
    framework::os::mktime(&mut tm).trunc::<u32>()
}

/// Seconds since [`city_serial_base`] (minus [`TIMEZONE`]), shifted left 4 bits, with the low 4 bits taken from one `RandomUint32Uniform()` draw.
pub fn city_serial_number(now: u32, base: u32, rng: &mut Random) -> u32 {
    let t = now.wrapping_sub(base.wrapping_sub(TIMEZONE)) << 4;
    (rng.random_uint32_uniform_raw() & 0xf) | t
}

/// Reads the current time, creates a random generator seeded from time and clock, then combines them with the base time via [`city_serial_number`].
pub fn create_city_serial_number() -> u32 {
    // time(NULL) through the platform clock (framework::clock; fixed in deterministic mode).
    let now = framework::clock::c_time().trunc::<u32>();
    let mut rng = Random::new(u32::MAX);
    let base = city_serial_base();
    city_serial_number(now, base, &mut rng)
}

/// Save games are accepted when their app load/save version is in 62..=66.
pub const SAVE_GAME_VERSION_MIN: u32 = 62;
/// Width of the accepted version range: 62 to 66 inclusive.
pub const SAVE_GAME_VERSION_SPAN: u32 = 5;

/// Creates the DB segment that a save game is opened into.
fn new_db_segment() -> Rc<dyn DBSegmentInterface> {
    crate::db_segment_packed_file::DBSegment::new()
}

/// Opens a save game: creates a new segment and opens the save into it via [`open_save_game_segment`] on its persist-segment face.
pub fn open_save_game(path: &EngineString, read_only: bool, check_version: bool) -> Option<Rc<dyn PersistDBSegment>> {
    let seg = new_db_segment().as_igz_persist_db_segment()?;
    open_save_game_segment(seg, path, read_only, check_version)
}

/// Once the segment exists: take a reference and initialise it; if init fails, the segment is released and null returned. Sets the path and opens it (writable unless read-only); a failed open shuts down and releases it.
/// Then the version is read: if it is in 62..=66, or `check_version` is false, the open segment is returned and the caller receives the reference. Otherwise it is shut down and released without being closed first, and null is returned.
pub fn open_save_game_segment(
    seg: Rc<dyn PersistDBSegment>,
    path: &EngineString,
    read_only: bool,
    check_version: bool,
) -> Option<Rc<dyn PersistDBSegment>> {
    framework::refcount::add_ref(&*seg);
    if seg.init() {
        seg.set_path(path);
        if seg.open(!read_only, read_only) {
            let version = read_app_load_save_version(&*seg);
            if version.wrapping_sub(SAVE_GAME_VERSION_MIN) < SAVE_GAME_VERSION_SPAN || !check_version {
                return Some(seg);
            }
        }
        seg.shutdown();
    }
    framework::refcount::release(&*seg);
    None
}

/// Key of the regional city record written by [`write_regional_city_segment`]: type 0xca027edb, group 0xca027ee1, instance 0, version 1.
pub const REGIONAL_CITY_RECORD: (u32, u32, u32, u16) = (0xca02_7edb, 0xca02_7ee1, 0, 1);

// Opens an auto-save stream on the segment (see [`AutoSaveStream::new`]); its destructor is the struct's `Drop`.
fn open_auto_save_stream(seg: &Rc<dyn PersistDBSegment>, t: u32, g: u32, i: u32, version: u16) -> AutoSaveStream {
    AutoSaveStream::new(Some(seg), t, g, i, version)
}

/// DBSegmentOStreamInterface derives from OStream in the original (same slots 3..20), so
/// `WriteRegionalCity` hands the stream to Write(OStream&) as is. The av_iface traits are
/// separate: this view forwards each slot.
struct SegmentOStreamView(Rc<dyn DBSegmentOStreamInterface>);

impl framework::Object for SegmentOStreamView {
    /// The same object in the original: the interface lookup reaches the stream's own faces (the
    /// DBSegmentOStreamInterface 0x6999a8fb the variant and persist-ref writers ask for).
    fn by_id(self: std::rc::Rc<Self>, iid: u32) -> Option<framework::DynObj> {
        std::rc::Rc::clone(&self.0).by_id(iid)
    }
    fn sync_role(self: std::rc::Rc<Self>, handle: *const (), want: std::any::TypeId) -> bool {
        std::rc::Rc::clone(&self.0).sync_role(handle, want)
    }
    // AddRef / Release / RefCount kept as written: they do more than count (a forward
    // to a base, a last-release action, a fake that logs the call)
    fn count_op(&self, op: framework::refcount::Op) -> u32 {
        match op {
            framework::refcount::Op::AddRef => framework::refcount::add_ref(&*self.0),
            framework::refcount::Op::Release => framework::refcount::release(&*self.0),
            framework::refcount::Op::Get => framework::refcount::get(&*self.0),
        }
    }
}

impl OStream for SegmentOStreamView {
    /// The segment stream this view wraps.
    fn as_db_segment_o_stream(&self) -> Option<Rc<dyn DBSegmentOStreamInterface>> {
        Some(self.0.clone())
    }
    framework::delegate! { to self.0;
        fn flush(&self);
        fn set_sint8(&self, value: i8) -> bool;
        fn set_uint8(&self, value: u8) -> bool;
        fn set_sint16(&self, value: i16) -> bool;
        fn set_uint16(&self, value: u16) -> bool;
        fn set_sint32(&self, value: i32) -> bool;
        fn set_uint32(&self, value: u32) -> bool;
        fn set_sint64(&self, value: i64) -> bool;
        fn set_uint64(&self, value: u64) -> bool;
        fn set_float32(&self, value: f32) -> bool;
        fn set_float64(&self, value: f64) -> bool;
    }
    fn set_rz_char_str(&self, value: &std::ffi::CStr) -> u32 {
        let s = value;
        u32::from(self.0.set_rz_char_str(&s.to_string_lossy()))
    }
    framework::delegate! { to self.0;
        fn set_gz_str(&self, string: &EngineString) -> bool;
        fn set_gz_serializable(&self, serializable: &dyn Serializable) -> bool;
    }
    fn set_void(&self, value: &[u8]) -> bool {
        self.0.set_void(value)
    }
    framework::delegate! { to self.0;
        fn get_error(&self) -> bool;
        fn set_user_data(&self, user_data: Option<&Rc<dyn VariantInterface>>);
        fn get_user_data(&self) -> Option<Rc<dyn VariantInterface>>;
    }
}

/// Writes the city into the segment's regional city record. Opens an auto-save stream on [`REGIONAL_CITY_RECORD`]; if it does not open, returns false.
/// Otherwise queries the city for its serializable interface; with none, returns false. Else the interface's Write is run on the stream and its result returned. The interface is released when it was obtained, and the stream is dropped on every path.
pub fn write_regional_city_segment(seg: &Rc<dyn PersistDBSegment>, city: &Rc<dyn RegionalCityInterface>) -> bool {
    let (t, g, i, v) = REGIONAL_CITY_RECORD;
    let stream = open_auto_save_stream(seg, t, g, i, v);
    write_regional_city_to(&stream, city)
}

/// Writes the city to an already-open stream.
fn write_regional_city_to(stream: &AutoSaveStream, city: &Rc<dyn RegionalCityInterface>) -> bool {
    if !stream.is_open() {
        return false;
    }
    // The query goes through the city's `Rc`, as in [`sc4_read_regional_city`]. The typed query does not add a reference; the explicit AddRef here stands in for the reference a raw query would add, paired with the Release below.
    let Some(ser) = framework::concrete_slot::role_of::<dyn Serializable, _>(city) else {
        return false;
    };
    framework::refcount::add_ref(&*ser);
    let ok = match stream.output_stream.as_ref() {
        Some(os) => ser.write(&SegmentOStreamView(os.clone())),
        None => false,
    };
    framework::refcount::release(&*ser);
    ok
}

/// Writes the city to the save at `path`: opens the save game, returning false if it fails to open; otherwise writes via [`write_regional_city_segment`], closes the save and returns the write's result.
/// Note the flags: the save is opened with both booleans true, which means the segment is opened as `Open(false, true)`.
pub fn write_regional_city(path: &EngineString, city: &Rc<dyn RegionalCityInterface>) -> bool {
    let Some(seg) = open_save_game(path, true, true) else {
        return false;
    };
    let r = write_regional_city_segment(&seg, city);
    close_save_game(&*seg);
    r
}

/// The segment input stream is a stream type that the original game derives from its general input
/// stream interface, with the same methods in the same order. `ReadRegionalCity` therefore
/// passes the stream held in the auto-load stream's `stream` field to the general stream reader as
/// is. The av_iface traits are separate, so this view forwards each method to the wrapped stream.
struct SegmentIStreamView(Rc<dyn DBSegmentIStreamInterface>);

impl framework::Object for SegmentIStreamView {
    /// The stream answers queries for its own faces: the segment input stream interface and the variant read operator.
    fn by_id(self: std::rc::Rc<Self>, iid: u32) -> Option<framework::DynObj> {
        std::rc::Rc::clone(&self.0).by_id(iid)
    }
    fn sync_role(self: std::rc::Rc<Self>, handle: *const (), want: std::any::TypeId) -> bool {
        std::rc::Rc::clone(&self.0).sync_role(handle, want)
    }
    // AddRef / Release / RefCount kept as written: they do more than count (a forward
    // to a base, a last-release action, a fake that logs the call)
    fn count_op(&self, op: framework::refcount::Op) -> u32 {
        match op {
            framework::refcount::Op::AddRef => framework::refcount::add_ref(&*self.0),
            framework::refcount::Op::Release => framework::refcount::release(&*self.0),
            framework::refcount::Op::Get => framework::refcount::get(&*self.0),
        }
    }
}

impl IStream for SegmentIStreamView {
    /// The segment stream this view wraps.
    fn as_db_segment_i_stream(&self) -> Option<Rc<dyn DBSegmentIStreamInterface>> {
        Some(self.0.clone())
    }
    framework::delegate! { to self.0;
        fn skip(&self, count: u32) -> bool;
        fn get_sint8(&self, out_number: &mut i8) -> bool;
        fn get_uint8(&self, out_byte: &mut u8) -> bool;
        fn get_sint16(&self, out_number: &mut i16) -> bool;
        fn get_uint16(&self, out_number: &mut u16) -> bool;
        fn get_sint32(&self, out_number: &mut i32) -> bool;
        fn get_uint32(&self, out_number: &mut u32) -> bool;
        fn get_sint64(&self, out_number: &mut i64) -> bool;
        fn get_uint64(&self, out_number: &mut u64) -> bool;
        fn get_float32(&self, out_number: &mut f32) -> bool;
        fn get_float64(&self, out_number: &mut f64) -> bool;
    }
    fn get_rz_char_str(&self, out: &mut [u8]) -> u32 {
        u32::from(self.0.get_rz_char_str(out))
    }
    framework::delegate! { to self.0;
        fn get_gz_str(&self, out_string: &mut EngineString) -> bool;
        fn get_gz_serializable(&self, serializable: &dyn Serializable) -> bool;
    }
    fn get_void(&self, out: &mut [u8]) -> bool {
        self.0.get_void(out)
    }
    framework::delegate! { to self.0;
        fn get_error(&self) -> bool;
        fn set_user_data(&self, user_data: Option<&Rc<dyn VariantInterface>>);
        fn get_user_data(&self) -> Option<Rc<dyn VariantInterface>>;
    }
}

/// Class id of the regional city, looked up when reading one.
pub const CLSID_REGIONAL_CITY: u32 = 0x6a03_7c24;

/// The city is created through the class-object service for [`CLSID_REGIONAL_CITY`]; when that fails, a new city is constructed directly.
/// Neither the service nor the city type is reachable from this crate, so the owner installs both with [`set_regional_city_class`].
#[derive(Clone, Copy)]
pub struct RegionalCityClass {
    /// `GetClassObject`: the city (its reference) or None.
    pub get_class_object: fn() -> Option<Rc<dyn RegionalCityInterface>>,
    /// `new RegionalCity()` (count 0).
    pub new_city: fn() -> Rc<dyn RegionalCityInterface>,
}

/// Installs the COM class object and the `new RegionalCity` of `ReadRegionalCity`.
pub fn set_regional_city_class(c: Option<RegionalCityClass>) {
    THREAD_STATE.with(|tls| tls.regional_city_class.set(c));
}

fn regional_city_class() -> RegionalCityClass {
    THREAD_STATE
        .with(|tls| std::cell::Cell::get(&tls.regional_city_class))
        .expect("GZCOM() and cSC4RegionalCity are not reachable from av-lib (set_regional_city_class)")
}

/// Reads the regional city from [`REGIONAL_CITY_RECORD`]: opens an auto-load stream on it, returning false if that fails.
/// Otherwise obtains a city from the class service (or constructs one), queries it for its serializable interface (false if none) and reads it from the stream; a failed read gives false.
/// On success the city is returned with a reference taken and initialised; every failure is `None`. The queried interface and the local city reference are released on every path, and the stream is dropped.
/// The queried `Rc` releases its reference on drop; the city's own add-ref/release pair is kept explicit.
pub fn read_regional_city(seg: Option<&Rc<dyn PersistDBSegment>>) -> Option<Rc<dyn RegionalCityInterface>> {
    let (t, g, i, _) = REGIONAL_CITY_RECORD;
    let stream = AutoLoadStream::new(seg, t, g, i);
    if !stream.is_open() {
        return None;
    }
    let class = regional_city_class();
    let city = if let Some(c) = (class.get_class_object)() {
        c
    } else {
        let c = (class.new_city)();
        framework::refcount::add_ref(&*c);
        c
    };
    let read = match framework::concrete_slot::role_of::<dyn Serializable, _>(&city) {
        None => None,
        Some(ser) => {
            let is = stream.stream.clone().expect("IsOpen: the stream at +0x10");
            if ser.read(&SegmentIStreamView(is)) {
                framework::refcount::add_ref(&*city); // Adds a reference to the city.
                city.init();
                Some(city.clone())
            } else {
                None
            }
        }
    };
    framework::refcount::release(&*city); // Releases the city's reference.
    read
}

/// Opens the save game at `path` with no segment and reads its regional city, then closes the save game.
/// When a segment is involved, the result of the segment overload is returned after closing.
pub fn read_regional_city_path(path: &EngineString) -> Option<Rc<dyn RegionalCityInterface>> {
    let seg = open_save_game(path, false, true)?;
    let r = read_regional_city(Some(&seg));
    close_save_game(&*seg);
    r
}

/// Loads every regional city in a directory. Used by region city loading and the import-city dialog.
/// Delegates to [`load_cities_from_directory_with`], passing [`read_regional_city_path`] as the reader.
pub fn load_cities_from_directory(out: &mut Vec<Rc<dyn RegionalCityInterface>>, dir: &str) -> bool {
    load_cities_from_directory_with(out, dir, &read_regional_city_path)
}

/// Returns false if the directory does not exist. Otherwise lists the directory's entries and, for each file whose extension is exactly `.sc4` (case-sensitive), calls `read` on the full path.
/// A city that is read is made writable if it is not already, pushed to `out`, and has its save file path set to that file.
/// The entry count is read once before iterating, so an empty listing skips the loop.
/// Returns true on this path.
pub fn load_cities_from_directory_with(
    out: &mut Vec<Rc<dyn RegionalCityInterface>>,
    dir: &str,
    read: &dyn Fn(&EngineString) -> Option<Rc<dyn RegionalCityInterface>>,
) -> bool {
    use framework::directory::{DirectoryListing, EntryKind};
    if !DirectoryListing::does_directory_exist(dir) {
        return false;
    }
    let d = DirectoryListing::new(dir, true, false, false);
    let n = d.directory_entry_count();
    for i in 0..n {
        let Some(e) = d.get_nth_entry(i) else { continue };
        if e.kind != EntryKind::File {
            continue;
        }
        let mut ext = EngineString::new();
        framework::file::get_path_extension(&EngineString::from_str(&e.name), &mut ext);
        if ext.as_str().len() != 4 || ext.as_str() != ".sc4" {
            continue;
        }
        let path = format!("{dir}{}", e.name);
        let rpath = EngineString::from_str(&path);
        let Some(city) = read(&rpath) else { continue };
        if !file_get_attribute_writable(&path) {
            file_set_attribute_writable(&path);
        }
        out.push(city.clone());
        city.set_city_save_file_path(&rpath);
    }
    true
}

/// Returns whether the file at `path` exists and has the owner-write permission bit set.
pub fn file_get_attribute_writable(path: &str) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::metadata(path).is_ok_and(|m| m.permissions().mode() & 0o200 != 0)
    }
    #[cfg(not(unix))]
    {
        std::fs::metadata(path).map(|m| !m.permissions().readonly()).unwrap_or(false)
    }
}

/// Sets the file's permissions to 0600 (owner read and write only).
pub fn file_set_attribute_writable(path: &str) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
    }
    #[cfg(not(unix))]
    {
        if let Ok(m) = std::fs::metadata(path) {
            let mut p = m.permissions();
            p.set_readonly(false);
            let _ = std::fs::set_permissions(path, p);
        }
    }
}

/// Resolves `rel` against `base`, writing the result into `out`.
fn resolve_path(out: &mut EngineString, rel: &EngineString, base: &EngineString) -> bool {
    framework::file::resolve_path(out, rel, Some(base))
}

/// Builds a save path for a city inside `dir`. The file name is `City - <city_name>.sc4`, sanitized, then resolved in `dir` into `out`.
/// While the path already exists: if `serial` is non-zero and the existing save's city serial is `serial` or 0, that save is reused and the loop stops (the read city is released either way).
/// Otherwise the name is rebuilt from the resolved path with ` (n)` inserted before the extension, where n = 2, 3, ..., and the check repeats.
/// Returns nothing; whatever a prior call left is not reported.
pub fn create_save_path_for_city_in(dir: &EngineString, city_name: &EngineString, serial: u32, out: &mut EngineString) {
    let mut name = EngineString::from_str(&format!("City - {}.sc4", city_name.as_str()));
    let src = EngineString::from_str(name.as_str());
    crate::utility::sanitize_file_name(&src, &mut name);
    let dir = EngineString::from_str(dir.as_str());
    resolve_path(out, &name, &dir);
    let base = out.as_str().to_owned();
    // RFind returns size_t (npos = -1 without a '.'); Insert takes its low 32 bits.
    let dot = out.as_str().rfind('.').map_or(u32::MAX, framework::cast::IntCast::trunc::<u32>);
    let mut n: u32 = 2;
    while framework::file::DiskFile::exists(out.as_str()) {
        if serial != 0
            && let Some(city) = crate::load_save_help_extra::read_regional_city_path(out)
        {
            let id = city.get_city_serial_number().cast_unsigned();
            let stop = id == serial || city.get_city_serial_number() == 0;
            city.shutdown();
            framework::refcount::release(&*city); // Releases the city.
            if stop {
                return;
            }
        }
        *out = EngineString::from_str(&base);
        out.insert(dot as usize, &format!(" ({n})"));
        n = n.wrapping_add(1);
    }
}

/// Builds the save path for a city in the active region's directory: the nation's region directory is combined with the active region's directory name, then the path is built as in the directory variant.
/// Performs no null checks, so the nation and active region must exist.
pub fn create_save_path_for_city(city_name: &EngineString, serial: u32, out: &mut EngineString) {
    let app = ctx().sc4();
    let nation = app.get_nation().expect("GetNation null: the original falls over here");
    let region = nation.get_active_region().expect("GetActiveRegion null: the original falls over here");
    let mut dir = nation.get_region_directory();
    let sub = region.get_directory_name();
    let base = EngineString::from_str(dir.as_str());
    resolve_path(&mut dir, &sub, &base);
    create_save_path_for_city_in(&dir, city_name, serial, out);
}

#[cfg(test)]
mod tests_load_cities_from_directory;

#[cfg(test)]
mod tests;
