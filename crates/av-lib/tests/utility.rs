//! Behaviour of the helpers in `utility`: string length limiting without splitting characters, the resource error
//! text table, the file-name sanitizer, the auto-flush and auto-pause guards with their services, the money string
//! symbol, and a save record viewed as a file (positions, clamped reads, seeks, contents, closing).

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use av_iface::{EngineString, PersistDBRecord, PersistDBSerialRecord};
use av_lib::utility::*;
use framework::file::FileInterface;
use framework::ini::IniFileSource;
use persist::iface::FakePersistDBSerialRecord;

// --- String length limit ----------------------------------------------------------------------

/// One byte per character, as for single-byte code pages.
fn ascii_len(rest: &[u8], left: u32, _flags: i32) -> u32 {
    u32::from(left > 0 && !rest.is_empty())
}

/// The UTF-8 sequence length of the character starting `rest`, from its lead byte.
fn utf8_len(rest: &[u8], left: u32, _flags: i32) -> u32 {
    if left == 0 || rest.is_empty() {
        return 0;
    }
    match rest[0] {
        0x00..=0x7f => 1,
        0xc0..=0xdf => 2,
        0xe0..=0xef => 3,
        _ => 4,
    }
}

fn limit(s: &str, max: u32, f: &dyn Fn(&[u8], u32, i32) -> u32) -> (String, bool) {
    let mut r = EngineString::from_str(s);
    let cut = limit_string_length(&mut r, max, f);
    (r.as_str().to_owned(), cut)
}

/// A string within the limit is untouched; a longer one is cut to exactly the limit for single-byte characters.
#[test]
fn limit_single_byte_strings() {
    assert_eq!(limit("Springfield", 6, &ascii_len), ("Spring".into(), true));
    assert_eq!(limit("Springfield", 11, &ascii_len), ("Springfield".into(), false));
    assert_eq!(limit("Springfield", 100, &ascii_len), ("Springfield".into(), false));
    assert_eq!(limit("Springfield", 0, &ascii_len), (String::new(), true));
    assert_eq!(limit("", 0, &ascii_len), (String::new(), false));
}

/// Multi-byte characters are never split: the cut falls before a character that would cross the limit.
#[test]
fn limit_never_splits_a_character() {
    // "Café!" is C a f (1 byte each), é (2 bytes), ! (1 byte): 6 bytes.
    assert_eq!(limit("Café!", 4, &utf8_len), ("Caf".into(), true));
    assert_eq!(limit("Café!", 5, &utf8_len), ("Café".into(), true));
    assert_eq!(limit("Café!", 6, &utf8_len), ("Café!".into(), false));
    // Three-byte characters: a limit of 7 keeps two of them (6 bytes).
    assert_eq!(limit("日本語", 7, &utf8_len), ("日本".into(), true));
    assert_eq!(limit("日本語", 2, &utf8_len), (String::new(), true));
}

/// A character length of zero ends the walk: the string is cut there even when the limit would allow more.
#[test]
fn limit_stops_at_a_zero_length_character() {
    let stop_at_tab = |rest: &[u8], left: u32, _f: i32| u32::from(left > 0 && rest[0] != b'\t');
    assert_eq!(limit("ab\tcd", 10, &stop_at_tab), ("ab".into(), true));
    assert_eq!(limit("\tabc", 10, &stop_at_tab), (String::new(), true));
}

// --- Resource error text ----------------------------------------------------------------------

/// Codes 3 to 20 index the per-language table; everything else (including codes that wrap below 3) gets the English
/// default, which codes 12 and 13 also carry.
#[test]
fn resource_error_text_table_bounds() {
    for code in [0u32, 1, 2, 21, 22, 1000, u32::MAX] {
        assert_eq!(resource_error_text(code), K_RESOURCE_ERROR_DEFAULT, "code {code}");
    }
    for code in 3u32..=20 {
        assert_eq!(resource_error_text(code), K_RESOURCE_ERROR_TABLE[(code - 3) as usize]);
    }
    assert!(resource_error_text(3).starts_with(b"Donn\xe9es du jeu"));
    assert!(resource_error_text(4).starts_with(b"Es k\xf6nnen"));
    assert_eq!(resource_error_text(12), K_RESOURCE_ERROR_DEFAULT);
    assert_eq!(resource_error_text(13), K_RESOURCE_ERROR_DEFAULT);
    assert!(resource_error_text(20).ends_with(b"."));
}

/// The error display shows the chosen text once, with message-box flag 0.
#[test]
fn resource_error_display_uses_flag_zero() {
    let shown = RefCell::new(Vec::new());
    display_resource_error(5, &|text, flag| shown.borrow_mut().push((text.to_vec(), flag)));
    assert_eq!(*shown.borrow(), [(K_RESOURCE_ERROR_TABLE[2].to_vec(), 0)]);
}

// --- File names -------------------------------------------------------------------------------

fn sanitize(s: &str, mfnv: &dyn Fn(&EngineString, &mut EngineString)) -> String {
    let mut out = EngineString::from_str("previous");
    sanitize_file_name_with(&EngineString::from_str(s), &mut out, mfnv);
    out.as_str().to_owned()
}

/// After the validity step, runs of spaces collapse to one and the ends are trimmed; the output is replaced.
#[test]
fn sanitizer_collapses_spaces_and_trims() {
    let identity = |src: &EngineString, dst: &mut EngineString| *dst = EngineString::from_str(src.as_str());
    assert_eq!(sanitize("a  b     c", &identity), "a b c");
    assert_eq!(sanitize("   City  ", &identity), "City");
    assert_eq!(sanitize("", &identity), "");
    assert_eq!(sanitize("plain", &identity), "plain");
}

/// The collapse runs on the validity step's output, so spaces it introduces collapse too.
#[test]
fn sanitizer_collapses_after_the_validity_step() {
    let slash_to_space =
        |src: &EngineString, dst: &mut EngineString| *dst = EngineString::from_str(&src.as_str().replace('/', " "));
    assert_eq!(sanitize("A / B", &slash_to_space), "A B");
    assert_eq!(sanitize("/x/", &slash_to_space), "x");
}

/// A name that is already valid passes the real sanitizer unchanged.
#[test]
fn real_sanitizer_keeps_valid_names() {
    let mut out = EngineString::new();
    sanitize_file_name(&EngineString::from_str("City - Springfield.sc4"), &mut out);
    assert_eq!(out.as_str(), "City - Springfield.sc4");
}

// --- Auto flush -------------------------------------------------------------------------------

/// A timer whose elapsed time the test controls; it logs starts and restarts.
struct Timer<'a> {
    now: &'a Cell<u32>,
    log: &'a RefCell<Vec<String>>,
}

impl TimerOps for Timer<'_> {
    fn start(&mut self) {
        self.log.borrow_mut().push("start".into());
    }
    fn get_elapsed_time(&self) -> u32 {
        self.now.get()
    }
    fn restart(&mut self) -> u32 {
        let t = self.now.replace(0);
        self.log.borrow_mut().push(format!("restart {t}"));
        t
    }
}

struct Wm<'a>(&'a RefCell<Vec<String>>);

impl WinMgrUtil for Wm<'_> {
    fn flush_input_message_queue(&self) {
        self.0.borrow_mut().push("flush".into());
    }
    fn is_modal(&self) -> bool {
        false
    }
}

/// The guard starts its timer; before the interval a flush only reports the elapsed time, from the interval on it
/// flushes the queue and restarts the timer; dropping the guard flushes once more.
#[test]
fn auto_flush_waits_for_the_interval() {
    let now = Cell::new(0);
    let log = RefCell::new(Vec::new());
    let wm = Wm(&log);
    {
        let mut g = AutoFlushInputMessageQueue::new(100, Box::new(Timer { now: &now, log: &log }), Some(&wm));
        assert_eq!(*log.borrow(), ["start"]);
        now.set(99);
        assert_eq!(g.flush(), 99);
        assert_eq!(log.borrow().len(), 1, "nothing flushed before the interval");
        now.set(100);
        assert_eq!(g.flush(), 100);
        assert_eq!(*log.borrow(), ["start", "flush", "restart 100"]);
        now.set(250);
    }
    assert_eq!(*log.borrow(), ["start", "flush", "restart 100", "flush", "restart 250"]);
}

/// Without a window manager the guard still restarts its timer, and a drop before the interval flushes nothing.
#[test]
fn auto_flush_without_a_window_manager() {
    let now = Cell::new(0);
    let log = RefCell::new(Vec::new());
    {
        let mut g = AutoFlushInputMessageQueue::new(10, Box::new(Timer { now: &now, log: &log }), None);
        now.set(15);
        assert_eq!(g.flush(), 15);
        now.set(3);
    }
    assert_eq!(*log.borrow(), ["start", "restart 15"]);
}

// --- Game pause -------------------------------------------------------------------------------

#[derive(Default)]
struct Services {
    log: RefCell<Vec<String>>,
}

impl Services {
    fn push(&self, s: &str) {
        self.log.borrow_mut().push(s.into());
    }
    fn take(&self) -> Vec<String> {
        std::mem::take(&mut *self.log.borrow_mut())
    }
}

impl GraphicSystemPause for Services {
    fn pause_draw(&self) {
        self.push("draw off");
    }
    fn unpause_draw(&self) {
        self.push("draw on");
    }
}

impl AnimationTickPause for Services {
    fn pause_animation_system(&self, pause: bool) {
        self.push(if pause { "anim off" } else { "anim on" });
    }
}

impl SimulatorPause for Services {
    fn hidden_pause(&self) {
        self.push("sim off");
    }
    fn hidden_resume(&self) {
        self.push("sim on");
    }
}

impl AppUtil for Services {
    fn get_popup_dialogs_enabled(&self) -> bool {
        true
    }
    fn hidden_pause_clock(&self, pause: bool) {
        self.push(if pause { "clock off" } else { "clock on" });
    }
}

impl LanguageUtilityMoney for Services {
    fn make_money_string(&self, value: i64, out: &mut EngineString, symbol: Option<&EngineString>) -> bool {
        *out = EngineString::from_str(&format!("{}{value}", symbol.map_or("?", EngineString::as_str)));
        true
    }
}

fn all(s: &Services) -> UtilityServices<'_> {
    UtilityServices { gs: Some(s), atm: Some(s), sim: Some(s), app: Some(s), ..Default::default() }
}

/// Pausing and resuming reach drawing, animation, simulation and the clock in that order.
#[test]
fn game_pause_reaches_every_selected_system_in_order() {
    let s = Services::default();
    pause_game(true, true, true, true, true, &all(&s));
    assert_eq!(s.take(), ["draw off", "anim off", "sim off", "clock off"]);
    pause_game(false, true, true, true, true, &all(&s));
    assert_eq!(s.take(), ["draw on", "anim on", "sim on", "clock on"]);
}

/// Systems not selected, or whose service is missing, are skipped.
#[test]
fn game_pause_skips_unselected_and_missing_systems() {
    let s = Services::default();
    pause_game(true, false, true, false, true, &all(&s));
    assert_eq!(s.take(), ["anim off", "clock off"]);
    pause_game(true, true, true, true, true, &UtilityServices { sim: Some(&s), ..Default::default() });
    assert_eq!(s.take(), ["sim off"]);
    pause_game(true, true, true, true, true, &UtilityServices::default());
}

/// The pause guard pauses its subset on creation and resumes the same subset when dropped.
#[test]
fn auto_game_pause_resumes_what_it_paused() {
    let s = Services::default();
    {
        let _g = AutoGamePause::new(true, false, true, false, all(&s));
        assert_eq!(s.take(), ["draw off", "sim off"]);
    }
    assert_eq!(s.take(), ["draw on", "sim on"]);
}

/// The popup flag comes from the game service, and is false without one.
#[test]
fn popup_dialogs_enabled_needs_the_game_service() {
    let s = Services::default();
    assert!(get_popup_modal_dialogs_enabled(&all(&s)));
    assert!(!get_popup_modal_dialogs_enabled(&UtilityServices::default()));
}

/// Money strings are formatted by the language utility with the section-sign currency symbol.
#[test]
fn money_string_uses_the_simoleon_symbol() {
    let s = Services::default();
    let mut out = EngineString::new();
    format_money_string(-1250, &mut out, &UtilityServices { language_utility: Some(&s), ..Default::default() });
    assert_eq!(out.as_str(), "\u{a7}-1250");
}

// --- Save record as a file --------------------------------------------------------------------

/// A serial record over a byte buffer with a cursor.
struct Rec {
    data: RefCell<Vec<u8>>,
    pos: Cell<u32>,
}

impl Rec {
    fn new(bytes: &[u8]) -> Rc<Rec> {
        Rc::new(Rec { data: RefCell::new(bytes.to_vec()), pos: Cell::new(0) })
    }
}

impl framework::Object for Rec {}

impl FakePersistDBSerialRecord for Rec {
    fn as_igz_persist_db_record(&self) -> Option<Rc<dyn PersistDBRecord>> {
        None
    }
    fn get_size(&self) -> u32 {
        self.data.borrow().len() as u32
    }
    fn get_position(&self) -> u32 {
        self.pos.get()
    }
    fn seek_absolute(&self, pos: u32) -> bool {
        let ok = pos <= FakePersistDBSerialRecord::get_size(self);
        if ok {
            self.pos.set(pos);
        }
        ok
    }
    fn seek_relative(&self, delta: i32) -> bool {
        let to = i64::from(self.pos.get()) + i64::from(delta);
        (0..=i64::from(FakePersistDBSerialRecord::get_size(self))).contains(&to)
            && FakePersistDBSerialRecord::seek_absolute(self, to as u32)
    }
    fn get_field_void(&self, dst: &mut [u8], count: u32) -> bool {
        let (p, n) = (self.pos.get() as usize, count as usize);
        let data = self.data.borrow();
        let Some(src) = data.get(p..p + n) else { return false };
        let m = n.min(dst.len());
        dst[..m].copy_from_slice(&src[..m]);
        self.pos.set((p + n) as u32);
        true
    }
    fn set_field_void(&self, src: &[u8]) -> bool {
        let p = self.pos.get() as usize;
        let mut data = self.data.borrow_mut();
        data.truncate(p);
        data.extend_from_slice(src);
        self.pos.set(data.len() as u32);
        true
    }
}

fn file_over(bytes: &[u8]) -> (Rc<DBSerialRecordAsFile>, Rc<Rec>) {
    let rec = Rec::new(bytes);
    (DBSerialRecordAsFile::new(Some(rec.clone() as Rc<dyn PersistDBSerialRecord>)), rec)
}

/// Without a record every operation reports failure: position -1, length 0, failed seeks and reads, closed, and open
/// modes access 0, create 3, share 1.
#[test]
fn record_file_without_a_record() {
    let f = DBSerialRecordAsFile::new(None);
    assert_eq!((f.position(), f.length(), f.seek_to_begin()), (-1, 0, -1));
    let mut buf = [0u8; 4];
    let mut count = 4;
    assert!(!f.read_with_count(&mut buf, &mut count));
    assert!(!FileInterface::read(&*f, &mut buf));
    assert_eq!(FileInterface::seek_to_relative_position(&*f, 1), -1);
    assert_eq!(FileInterface::seek_to_position(&*f, 0), -1);
    assert!(!FileInterface::is_open(&*f) && !FileInterface::exists(&*f) && !FileInterface::close(&*f));
    let (mut a, mut c, mut s) = (9, 9, 9);
    assert!(!FileInterface::get_open_modes(&*f, &mut a, &mut c, &mut s));
    assert_eq!((a, c, s), (0, 3, 1));
    assert!(IniFileSource::contents(&*f).is_empty());
    assert!(!IniFileSource::write(&*f, b"x"));
    assert_eq!(IniFileSource::position(&*f), u32::MAX);
}

/// A read past the end is clamped to the bytes left after the position, and the count reports what was read.
#[test]
fn record_file_clamps_reads_to_the_remaining_bytes() {
    let (f, _rec) = file_over(b"0123456789");
    assert_eq!(f.length(), 10);
    assert_eq!(FileInterface::seek_to_position(&*f, 7), 7);
    let mut buf = [0u8; 8];
    let mut count = 5;
    assert!(f.read_with_count(&mut buf, &mut count));
    assert_eq!(count, 3);
    assert_eq!(&buf[..3], b"789");
    assert_eq!(f.position(), 10);
    let mut count = 4;
    assert!(f.read_with_count(&mut buf, &mut count));
    assert_eq!(count, 0, "nothing is left at the end");
}

/// Relative seeks move from the current position and report the new one; a seek outside the record fails, reports
/// -1 and leaves the position.
#[test]
fn record_file_seeks() {
    let (f, _rec) = file_over(b"abcdefgh");
    assert_eq!(FileInterface::seek_to_position(&*f, 2), 2);
    assert_eq!(FileInterface::seek_to_relative_position(&*f, 3), 5);
    assert_eq!(FileInterface::seek_to_relative_position(&*f, -10), -1);
    assert_eq!(f.position(), 5);
    assert_eq!(FileInterface::seek_to_position(&*f, 9), -1);
    assert_eq!(f.seek_to_begin(), 0);
    assert_eq!(f.position(), 0);
    let mut two = [0u8; 2];
    assert!(FileInterface::read(&*f, &mut two));
    assert_eq!(&two, b"ab");
}

/// The contents are the whole record whatever the position, and writing goes through the record.
#[test]
fn record_file_contents_and_write() {
    let (f, rec) = file_over(b"[Section]\nKey=1\n");
    FileInterface::seek_to_position(&*f, 5);
    assert_eq!(IniFileSource::contents(&*f), b"[Section]\nKey=1\n");
    assert!(IniFileSource::write(&*f, b"Other=2\n"));
    assert_eq!(*rec.data.borrow(), b"[Section]\nKey=1\nOther=2\n");
    assert!(FileInterface::is_db_serial_record_file(&*f));
    assert_eq!(FileInterface::get_path(&*f), "");
}

/// With a record the open modes report read-only access; opening by mode always fails; closing drops the record once.
#[test]
fn record_file_open_modes_and_close() {
    let (f, rec) = file_over(b"x");
    let (mut a, mut c, mut s) = (0, 0, 0);
    assert!(FileInterface::get_open_modes(&*f, &mut a, &mut c, &mut s));
    assert_eq!((a, c, s), (1, 3, 1));
    assert!(!FileInterface::open(&*f, 1, 3, 1));
    assert!(FileInterface::is_open(&*f));
    assert_eq!(Rc::strong_count(&rec), 2);
    assert!(FileInterface::close(&*f));
    assert_eq!(Rc::strong_count(&rec), 1, "the held reference is released");
    assert!(!FileInterface::is_open(&*f));
    assert!(!FileInterface::close(&*f));
}

/// The record can be swapped; the getter returns the record currently held.
#[test]
fn record_file_swaps_records() {
    let (f, first) = file_over(b"one");
    let second = Rec::new(b"second");
    assert!(f.set_db_serial_record(Some(second.clone() as Rc<dyn PersistDBSerialRecord>)));
    assert_eq!(f.length(), 6);
    let held = f.get_db_serial_record().unwrap();
    assert!(std::ptr::addr_eq(Rc::as_ptr(&held), Rc::as_ptr(&second)));
    assert_eq!(Rc::strong_count(&first), 1);
    assert!(f.set_db_serial_record(None));
    assert_eq!(f.length(), 0);
}
