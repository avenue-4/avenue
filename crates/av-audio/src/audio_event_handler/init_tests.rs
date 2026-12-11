//! Describes what `Init` subscribes to, in order, and what a delivered message asks of the sound system and the scape manager. Message IDs are written as literal values, not as named constants.
use super::*;
use crate::audio_preferences::{self, AudioPreferences, AudioPrefsEnv, ComObj, VArg, VRet};
use av_iface::{FakeAudioScapeManagerInterface, Vector3};
use framework::Object;
use framework::message2::{Message2, MessageRef, MessageTarget2Interface, StandardMessage};
use std::cell::RefCell;

type Log = Rc<RefCell<Vec<String>>>;

fn arg(a: &A) -> String {
    match a {
        A::I(v) => format!("{v:#x}"),
        A::F(f) => format!("{f}"),
        A::Me(o) => format!("me+{o:#x}"),
        A::Obj(Some(_)) => "obj".into(),
        A::Obj(None) => "null".into(),
        A::Str(s) => s.clone(),
        _ => "?".into(),
    }
}

/// An object a slot answers: (slot offset, argument, the object).
type SlotObj = (u16, u32, Rc<dyn HObj>);

/// A slot object that logs `label.+off args` and answers the objects it was given per slot.
struct Slot {
    label: &'static str,
    log: Log,
    objs: RefCell<Vec<SlotObj>>,
}

impl Slot {
    fn new(label: &'static str, log: &Log) -> Rc<Slot> {
        Rc::new(Slot { label, log: log.clone(), objs: RefCell::new(Vec::new()) })
    }
    /// Slot `off` answers `o` (for `GetSystemService`: when its first argument is `key`).
    fn give(&self, off: u16, key: u32, o: Rc<dyn HObj>) {
        self.objs.borrow_mut().push((off, key, o));
    }
}

impl HObj for Slot {
    fn vcall(&self, off: u16, args: &[A]) -> R {
        let mut r = R { i: 1, ..Default::default() };
        if off == 0x8 || off == 0x10 {
            return r;
        }
        let key = match args.first() {
            Some(A::I(v)) => (*v).trunc::<u32>(),
            _ => 0,
        };
        r.obj =
            self.objs.borrow().iter().find(|(o, k, _)| *o == off && (*k == key || *k == 0)).map(|(_, _, x)| x.clone());
        if off != 0x28 || self.label != "fw" {
            let a: Vec<String> = args.iter().map(arg).collect();
            self.log.borrow_mut().push(format!("{}.+{off:#x} {}", self.label, a.join(" ")));
        }
        r.i = u64::from(r.obj.is_some()) | u64::from(self.label != "fw");
        r
    }
}

struct Env {
    fw: Rc<Slot>,
    ms: Rc<Slot>,
    ms2: Rc<Slot>,
    snd: Rc<Slot>,
    gs: Rc<Slot>,
}

impl AudioEventHandlerEnv for Env {
    fn framework(&self) -> Option<Rc<dyn HObj>> {
        Some(self.fw.clone())
    }
    fn ms(&self) -> Option<Rc<dyn HObj>> {
        Some(self.ms.clone())
    }
    fn ms2(&self) -> Option<Rc<dyn HObj>> {
        Some(self.ms2.clone())
    }
    fn ss(&self) -> Option<Rc<dyn HObj>> {
        Some(self.snd.clone())
    }
    fn city(&self) -> Option<Rc<dyn HObj>> {
        None
    }
    fn view_utilities_f30(&self) -> [u32; 2] {
        [800, 600]
    }
    fn gs(&self) -> Option<Rc<dyn HObj>> {
        Some(self.gs.clone())
    }
    fn sound_system(&self) -> Option<Rc<dyn HObj>> {
        Some(self.snd.clone())
    }
    fn new_message2_standard(&self) -> Rc<dyn HObj> {
        Rc::new(MessageObj(StandardMessage::new()))
    }
}

/// The preferences' environment: the shared audio block and a message server that logs posts.
struct PrefsEnv {
    prefs: Rc<RefCell<AudioPreferences>>,
    log: Log,
}

struct PrefsMs2(Log);

impl ComObj for PrefsMs2 {
    fn vcall(&self, off: u16, args: &[VArg]) -> VRet {
        if let (0x20, Some(VArg::Msg(m))) = (off, args.first()) {
            self.0.borrow_mut().push(format!("prefs.post {:#010x} {}", m.get_type(), m.get_data(1)));
        }
        VRet { i: 1, ..Default::default() }
    }
}

impl AudioPrefsEnv for PrefsEnv {
    fn win_mgr(&self) -> Option<Rc<dyn ComObj>> {
        None
    }
    fn sound_system(&self) -> Option<Rc<dyn ComObj>> {
        None
    }
    fn radio_service(&self) -> Option<Rc<dyn ComObj>> {
        None
    }
    fn ms2(&self) -> Option<Rc<dyn ComObj>> {
        Some(Rc::new(PrefsMs2(self.log.clone())))
    }
    fn rm(&self) -> Option<Rc<dyn ComObj>> {
        None
    }
    fn win_location_saver(&self) -> Option<Rc<dyn ComObj>> {
        None
    }
    fn data_dir(&self) -> String {
        String::new()
    }
    fn audio_prefs(&self) -> Rc<RefCell<AudioPreferences>> {
        self.prefs.clone()
    }
    fn gs(&self) -> Rc<dyn ComObj> {
        unreachable!()
    }
    fn sl_string(&self, _: u32, _: u32) -> String {
        String::new()
    }
    fn file_exists(&self, _: &str) -> bool {
        false
    }
    fn sl_buffer_image(&self, _: u32, _: u32, _: u32) -> u64 {
        0
    }
    fn new_win_btn(&self) -> Rc<dyn ComObj> {
        unreachable!()
    }
    fn get_property_u32(&self, _: &Rc<dyn ComObj>, _: u32, _: &mut u32) -> bool {
        false
    }
    fn create_window_from_script(
        &self,
        _: u32,
        _: u32,
        _: u32,
        _: Option<&Rc<dyn ComObj>>,
        _: u32,
        _: u32,
    ) -> Option<Rc<dyn ComObj>> {
        None
    }
    fn game_pause(&self, _: bool, _: bool, _: bool, _: bool, _: bool) {}
}

/// A scape manager that logs the instance calls (through [`faces::ScapeManagerObj`]).
struct Scape(Log);

impl Object for Scape {}

impl FakeAudioScapeManagerInterface for Scape {
    fn insert_instance(&self, layer: u32, id: u32, p: &Vector3, r: f32) -> bool {
        self.0.borrow_mut().push(format!("scape.insert {layer:#010x} {id:#x} ({}, {}, {}) {r}", p.x, p.y, p.z));
        true
    }
    fn clear_all_layers(&self, scape_id: u32, clear_all: bool) -> bool {
        self.0.borrow_mut().push(format!("scape.clear_all {scape_id:#x} {clear_all}"));
        true
    }
    fn remove_instance(&self, layer: u32, id: u32) -> bool {
        self.0.borrow_mut().push(format!("scape.remove {layer:#010x} {id:#x}"));
        true
    }
}

struct World {
    log: Log,
    prefs: Rc<RefCell<AudioPreferences>>,
}

/// Installs both environments; `with_scape` decides whether GetSystemService(0x49e50ba1) answers.
fn world(with_scape: bool) -> World {
    let log: Log = Rc::default();
    let fw = Slot::new("fw", &log);
    let snd = Slot::new("snd", &log);
    let ms2 = Slot::new("ms2", &log);
    fw.give(0x28, 0x23ce_cba0, snd.clone());
    fw.give(0x28, 0x04fa_845b, ms2.clone());
    if with_scape {
        let scape: Rc<dyn av_iface::AudioScapeManagerInterface> = Rc::new(Scape(log.clone()));
        fw.give(0x28, 0x49e5_0ba1, Rc::new(faces::ScapeManagerObj(scape)));
    }
    let env = Env { fw, ms: Slot::new("ms", &log), ms2, snd, gs: Slot::new("gs", &log) };
    set_env(Some(Rc::new(env)));
    let prefs = Rc::new(RefCell::new(AudioPreferences::default()));
    // `StaticInit` reads the playlist exemplars, but the playlists play no part in what is tested here.
    audio_preferences::set_static_initialized(true);
    audio_preferences::set_env(Some(Rc::new(PrefsEnv { prefs: prefs.clone(), log: log.clone() })));
    World { log, prefs }
}

fn take(log: &Log, prefix: &str) -> Vec<String> {
    let v: Vec<String> = log.borrow().iter().filter(|l| l.starts_with(prefix)).cloned().collect();
    log.borrow_mut().retain(|l| !l.starts_with(prefix));
    v
}

fn adds(ids: &[u32], target: u8) -> Vec<String> {
    ids.iter().map(|id| format!("+0x28 me+{target:#x} {id:#x}")).collect()
}

fn strip(v: Vec<String>, label: &str) -> Vec<String> {
    v.into_iter().map(|l| l.trim_start_matches(label).to_string()).collect()
}

/// The 13 notifications registered by `Init`, in order (decimal: 651370177, 651370178, -985853782, 651370180, 651370181, 1249884137, 708499027, 174136116, 711007057, -1436476562, -1436219296, -1436219295, 1128837393).
const ORIGINAL_INIT_MS2: [u32; 13] = [
    0x26d31ec1, 0x26d31ec2, 0xc53d10aa, 0x26d31ec4, 0x26d31ec5, 0x4a7fb7e9, 0x2a3ad653, 0x0a611b34, 0x2a611b51,
    0xaa611b6e, 0xaa650860, 0xaa650861, 0x4348b111,
];
/// The two notifications Init registers, with ids 1656388418 and 1656388419.
const ORIGINAL_INIT_MS: [u32; 2] = [0x62ba7b42, 0x62ba7b43];
/// The 11 messages the city-open handler turns on, in order (-381259285, -381259283, -1991872010, -1444694301, -1976017448, -1439078048, 1240531217, -906952422, -365241805, -1980692378, -1443819963).
const ORIGINAL_CITY_MS2: [u32; 11] = [
    0xe94671eb, 0xe94671ed, 0x894671f6, 0xa9e3b6e3, 0x8a385dd8, 0xaa396960, 0x49f10111, 0xc9f1011a, 0xea3ada33,
    0x89f10866, 0xa9f10e45,
];

/// Init registers the handler with the sound system, then subscribes the two modal messages on
/// the old server and the 13 messages on MessageServer2Interface, in the original's order, then posts
/// the two exclusion lists (UpdateExclusionList(0) and (1), message 0x0a611b34). A second Init
/// does nothing.
#[test]
fn init_subscribes_the_originals_messages_in_order() {
    let w = world(true);
    let h = AudioEventHandler::create();
    assert!(h.init());
    assert!(h.initialized.get());
    assert_eq!(take(&w.log, "snd."), ["snd.+0x78 me+0x0"]);
    assert_eq!(strip(take(&w.log, "ms."), "ms."), adds(&ORIGINAL_INIT_MS, 0x8));
    assert_eq!(strip(take(&w.log, "ms2."), "ms2."), adds(&ORIGINAL_INIT_MS2, 0x10));
    assert_eq!(take(&w.log, "prefs."), ["prefs.post 0x0a611b34 1", "prefs.post 0x0a611b34 0"]);
    assert!(h.init());
    assert!(w.log.borrow().is_empty(), "{:?}", w.log.borrow());
}

/// First run (when the record's first-run flag is set): Init clears that flag, sets the music
/// volume from slider 720 and the
/// sound volume from slider 1024 (converted to a volume the same way), and sets bit 0 of the
/// record's flag bits.
#[test]
fn init_applies_the_first_run_audio_defaults() {
    let w = world(true);
    audio_preferences::set_tuner_vars(0, 1000, 1000, 4000, 0);
    w.prefs.borrow_mut().raw[0x66] = 1;
    w.prefs.borrow_mut().raw[0x24] = 0;
    assert!(AudioEventHandler::create().init());
    let p = w.prefs.borrow();
    assert_eq!(p.raw[0x66], 0);
    assert_eq!(p.raw[0x24] & 1, 1);
    assert_eq!(p.u32_at(0x8), audio_preferences::AudioPreferencesWinProc::get_volume_from_slider_value(720, 1));
    assert_eq!(p.u32_at(0x4), audio_preferences::AudioPreferencesWinProc::get_volume_from_slider_value(1024, 0));
}

/// Without the scape manager the original returns false before subscribing anything (the
/// subscriptions are in the else branch of `l104 == 0`).
#[test]
fn init_without_scape_manager_subscribes_nothing() {
    let w = world(false);
    let h = AudioEventHandler::create();
    assert!(!h.init());
    assert!(!h.initialized.get());
    assert_eq!(take(&w.log, "ms"), [] as [std::string::String; 0]);
}

fn message(ty: u32, d1: Option<u64>, d2: Option<u64>) -> Rc<StandardMessage> {
    let m = StandardMessage::new();
    m.set_type(ty);
    if let Some(d) = d1 {
        m.set_data(1, d);
    }
    if let Some(d) = d2 {
        m.set_data(2, d);
    }
    m
}

fn deliver(h: &AudioEventHandler, m: Rc<StandardMessage>) -> bool {
    MessageTarget2Interface::do_message(h, &(m as MessageRef))
}

/// The city opening (0x26d31ec1) reaches the city init/shutdown message handler through the message
/// dispatcher, which
/// turns on the 11 city messages; the city closing (0x26d31ec2) clears the scape manager's layers
/// and turns them off again.
#[test]
fn city_messages_turn_the_city_subscriptions_on_and_off() {
    let w = world(true);
    let h = AudioEventHandler::create();
    assert!(h.init());
    w.log.borrow_mut().clear();
    assert!(deliver(&h, message(0x26d31ec1, None, None)));
    assert_eq!(strip(take(&w.log, "ms2."), "ms2."), adds(&ORIGINAL_CITY_MS2, 0x10));
    assert!(deliver(&h, message(0x26d31ec2, None, None)));
    let off: Vec<String> = ORIGINAL_CITY_MS2.iter().map(|id| format!("+0x30 me+0x10 {id:#x}")).collect();
    assert_eq!(strip(take(&w.log, "ms2."), "ms2."), off);
    assert_eq!(take(&w.log, "scape."), ["scape.clear_all 0x0 false"]);
}

/// `SimSpeed` (0x4a7fb7e9) asks the sound system for the synchronous event 0x0baab7a4 with the
/// speed.
#[test]
fn sim_speed_requests_the_sound_event() {
    let w = world(true);
    let h = AudioEventHandler::create();
    assert!(h.init());
    w.log.borrow_mut().clear();
    assert!(deliver(&h, message(0x4a7fb7e9, Some(3), None)));
    assert_eq!(take(&w.log, "snd."), ["snd.+0x30 0xbaab7a4 0x3 0x0 0x0 0x0"]);
}

/// An automaton stop message (0xaa396960, a city message) posts the stop event 0x6a451908 for the sound of Data2.
#[test]
fn automaton_stop_posts_the_stop_sound() {
    let w = world(true);
    let h = AudioEventHandler::create();
    assert!(h.init());
    w.log.borrow_mut().clear();
    assert!(deliver(&h, message(0xaa396960, Some(1), Some(0x1234))));
    assert_eq!(take(&w.log, "snd."), ["snd.+0x50 0x6a451908 0x1234 0x0 0x0 0x0"]);
}

/// A crowd reaction (0xa9e3b6e3) with Data1 > 0 and an occupant in the `Object` slot puts an
/// instance of the automaton layer 0x49de8a94 at the occupant's position (OccupantInterface 0x26bb767e
/// `GetPosition`), radius 50; with Data1 0 it removes the occupant's instance from both layers.
#[test]
fn crowd_reaction_puts_the_occupant_in_the_automaton_layer() {
    let w = world(true);
    let h = AudioEventHandler::create();
    assert!(h.init());
    w.log.borrow_mut().clear();
    let occ = av_testkit::occupants::FakeOccupant::at_cell(1, 2, 3);
    let unk: Rc<dyn Object> = occ.clone();
    let id = (Rc::as_ptr(&unk).cast::<()>() as usize).trunc::<u32>();
    let m = message(0xa9e3b6e3, Some(2), Some(1));
    m.set_unknown(Some(unk.clone()));
    assert!(deliver(&h, m));
    assert_eq!(take(&w.log, "scape."), [format!("scape.insert 0x49de8a94 {id:#x} (40, 0, 56) 50")]);
    let m = message(0xa9e3b6e3, Some(0), Some(1));
    m.set_unknown(Some(unk));
    assert!(deliver(&h, m));
    assert_eq!(
        take(&w.log, "scape."),
        [format!("scape.remove 0x49de8a94 {id:#x}"), format!("scape.remove 0xa9de8b59 {id:#x}")]
    );
}

/// The old server's modal begin/end messages (0x62ba7b42/3) keep the window list. Other v1 messages are ignored.
#[test]
fn modal_messages_keep_the_modal_window_list() {
    let _w = world(true);
    let h = AudioEventHandler::create();
    assert!(h.init());
    let mut begin = av_win::message::Message::new(0x62ba7b42, 7, 99, 0);
    assert!(av_win::rz::MessageTarget::do_message(&*h, &mut begin));
    assert_eq!(h.modal_windows.borrow().len(), 1);
    let mut other = av_win::message::Message::new(0x62ba7b44, 7, 99, 0);
    assert!(av_win::rz::MessageTarget::do_message(&*h, &mut other));
    assert_eq!(h.modal_windows.borrow().len(), 1);
    let mut end = av_win::message::Message::new(0x62ba7b43, 7, 99, 0);
    assert!(av_win::rz::MessageTarget::do_message(&*h, &mut end));
    assert!(h.modal_windows.borrow().is_empty());
}
