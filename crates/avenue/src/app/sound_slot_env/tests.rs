use super::*;
use av_iface::msg::{self, MessageId};
use av_iface::prelude::ctx;
use framework::message2::Message2;
use std::any::Any;
use std::cell::RefCell;

/// The preferences record as plain bytes.
struct Prefs(RefCell<Vec<u8>>);

impl PreferencesBytesInterface for Prefs {
    fn bytes_mut(&self) -> std::cell::RefMut<'_, [u8]> {
        std::cell::RefMut::map(self.0.borrow_mut(), |v| v.as_mut_slice())
    }
    fn bytes(&self) -> std::cell::Ref<'_, [u8]> {
        std::cell::Ref::map(self.0.borrow(), |v| v.as_slice())
    }
}

/// A message server that records what it is asked to post.
#[derive(Default)]
struct FakeMs2 {
    posted: RefCell<Vec<(u32, bool)>>,
    /// (target address, add?, type) of Add/RemoveNotification.
    notes: RefCell<Vec<(usize, bool, u32)>>,
}

impl MessageServer2Interface for FakeMs2 {
    fn message_send(&self, _: &MessageRef) -> bool {
        false
    }
    fn message_post(&self, msg: &MessageRef, to_front: bool) -> bool {
        self.posted.borrow_mut().push((msg.get_type(), to_front));
        true
    }
    fn add_notification(&self, t: &TargetRef, ty: u32) -> bool {
        self.notes.borrow_mut().push((Rc::as_ptr(t).cast::<()>() as usize, true, ty));
        true
    }
    fn remove_notification(&self, t: &TargetRef, ty: u32) -> bool {
        self.notes.borrow_mut().push((Rc::as_ptr(t).cast::<()>() as usize, false, ty));
        true
    }
    fn general_message_post_to_target(&self, _: &MessageRef, _: &TargetRef) -> bool {
        false
    }
    fn cancel_general_message_posts_to_target(&self, _: &TargetRef) -> bool {
        false
    }
    fn on_tick(&self, _: u32) -> bool {
        false
    }
    fn get_message_queue_size(&self) -> u32 {
        0
    }
    fn set_always_clear_queue_on_tick(&self, _: bool) {}
}

#[test]
fn ms2_slots_post_the_message_object_and_the_flag() {
    let fake = Rc::new(FakeMs2::default());
    let s = Ms2Slots(fake.clone());
    let m = StandardMessage::new();
    m.set_type(<msg::RadioOnDemand as MessageId>::ID);
    let r = s.vcall(0x20, &[A::Obj(Some(Rc::new(MessageObj(m)))), A::I(1)]);
    assert_eq!(r.i, 1);
    assert_eq!(*fake.posted.borrow(), vec![(0xaa65_0861, true)]);
    // AddRef/Release do nothing (the Rc owns the object).
    assert_eq!(s.vcall(0x8, &[]).i, 1);
    assert_eq!(s.vcall(0x10, &[]).i, 1);
    // A missing message posts nothing.
    s.vcall(0x20, &[A::Obj(None), A::I(0)]);
    assert_eq!(fake.posted.borrow().len(), 1);
}

#[test]
#[should_panic(expected = "cIGZMessageTarget2 is not installed")]
fn ms2_slots_add_notification_needs_the_handler() {
    AudioEventHandlerEnvFace::set_handler_targets(HandlerTargets::default());
    Ms2Slots(Rc::new(FakeMs2::default())).vcall(0x28, &[A::Me(0x10), A::I(1)]);
}

struct Target;
impl framework::message2::MessageTarget2Interface for Target {
    fn do_message(&self, _: &MessageRef) -> bool {
        true
    }
}

#[test]
fn ms2_slots_add_and_remove_the_installed_handler() {
    let fake = Rc::new(FakeMs2::default());
    let s = Ms2Slots(fake.clone());
    // Nothing to remove while no handler is installed.
    AudioEventHandlerEnvFace::set_handler_targets(HandlerTargets::default());
    assert_eq!(s.vcall(0x30, &[A::Me(0x10), A::I(7)]).i, 0);
    assert!(fake.notes.borrow().is_empty());
    let t: TargetRef = Rc::new(Target);
    AudioEventHandlerEnvFace::set_handler_targets(HandlerTargets {
        message_target2: Some(t.clone()),
        ..Default::default()
    });
    assert_eq!(s.vcall(0x28, &[A::Me(0x10), A::I(0x26c63345)]).i, 1);
    assert_eq!(s.vcall(0x30, &[A::Me(0x10), A::I(0x26c63345)]).i, 1);
    let notes = fake.notes.borrow();
    assert_eq!(notes.len(), 2);
    assert!(notes.iter().all(|(p, _, _)| *p == Rc::as_ptr(&t).cast::<()>() as usize));
    assert_eq!(
        notes.iter().map(|(_, add, ty)| (*add, *ty)).collect::<Vec<_>>(),
        vec![(true, 0x26c63345), (false, 0x26c63345)]
    );
    drop(notes);
    AudioEventHandlerEnvFace::set_handler_targets(HandlerTargets::default());
}

#[test]
#[should_panic(expected = "not called by cSC4AudioEventHandler")]
fn ms2_slots_unused_slot_is_unreachable() {
    Ms2Slots(Rc::new(FakeMs2::default())).vcall(0x18, &[]);
}

#[test]
#[should_panic(expected = "only calls GetSystemService")]
fn framework_unused_slot_is_unreachable() {
    FrameworkSlots { sys: sound::gzsound::sys::SndSys::new() }.vcall(0x30, &[]);
}

#[test]
fn framework_hands_out_the_sound_system_only() {
    let f = FrameworkSlots { sys: sound::gzsound::sys::SndSys::new() };
    let r = f.vcall(0x28, &[A::I(u64::from(SID_SND_SYS)), A::I(0), A::Out]);
    assert_eq!(r.i, 1);
    let any: Rc<dyn Any> = r.obj.unwrap();
    assert!(any.downcast::<SndSysSlots>().is_ok());
    // The radio is the sound engine's (none in a test, so no service).
    let r = f.vcall(0x28, &[A::I(u64::from(av_audio::audio_event_handler::SID_RADIO)), A::I(0), A::Out]);
    assert!(r.obj.is_none() && r.i == 0);
}

struct Handler;
impl framework::Object for Handler {}
impl sound::interfaces::SndEventHandler for Handler {
    fn do_event(&self, _: &Rc<sound::gzsound::event::SndEvent>) -> bool {
        false
    }
}

#[test]
fn snd_sys_creates_posts_and_unregisters() {
    let sys = sound::gzsound::sys::SndSys::new();
    let s = SndSysSlots(sys.clone());
    // EventCreate(id, iid, out, d1..d4) hands back an event; PostEvent(evt) gives what the
    // system's PostEvent gives (the queue exists only after Init).
    let r = s.vcall(0x70, &[A::I(0x2a45_1905), A::I(0x5b52_3ba4), A::Out, A::I(3), A::I(4), A::I(0), A::I(0)]);
    assert_eq!(r.i, 1);
    let e = r.obj.clone().unwrap();
    let any: Rc<dyn Any> = e.clone();
    let ev = any.downcast::<SndEventSlots>().ok().unwrap();
    assert_eq!(ev.0.event_id(), 0x2a45_1905);
    assert_eq!((ev.0.data(0), ev.0.data(1)), (3, 4));
    let want = u64::from(sys.post_event(ev.0.clone()));
    assert_eq!(s.vcall(0x48, &[A::Obj(Some(e))]).i, want);
    assert_eq!(s.vcall(0x48, &[A::Obj(None)]).i, 0);
    // No handler installed: nothing was registered, UnregisterEventHandler is false.
    AudioEventHandlerEnvFace::set_handler_targets(HandlerTargets::default());
    assert_eq!(s.vcall(0x80, &[A::Me(0)]).i, 0);
    let h: Rc<dyn sound::interfaces::SndEventHandler> = Rc::new(Handler);
    sys.register_event_handler(h.clone());
    AudioEventHandlerEnvFace::set_handler_targets(HandlerTargets { snd_event_handler: Some(h), ..Default::default() });
    assert_eq!(s.vcall(0x80, &[A::Me(0)]).i, 1);
    AudioEventHandlerEnvFace::set_handler_targets(HandlerTargets::default());
    // EnumerateTargets over no targets: the callback never runs, the result stays true.
    assert_eq!(s.vcall(0x100, &[A::I(ENUM_FUNC_UPDATE_MIN_MAX_DISTANCES), A::I(0), A::I(0)]).i, 1);
    // No property cache before Init.
    let r = s.vcall(0x150, &[A::Out]);
    assert!(r.obj.is_none() && r.i == 0);
}

#[test]
#[should_panic(expected = "unknown enum function")]
fn snd_sys_enumerate_takes_only_the_handler_function() {
    SndSysSlots(sound::gzsound::sys::SndSys::new()).vcall(0x100, &[A::I(0x1234), A::I(0), A::I(0)]);
}

#[test]
#[should_panic(expected = "not called by cSC4AudioEventHandler")]
fn snd_sys_unused_slot_is_unreachable() {
    SndSysSlots(sound::gzsound::sys::SndSys::new()).vcall(0x178, &[]);
}

/// A register set that records `SetRegisterVal`.
#[derive(Default)]
struct Regs(RefCell<Vec<(i32, i32, bool)>>);
impl framework::Object for Regs {}
impl sound::interfaces::SndRegisterSet for Regs {
    fn set_register_val(&self, id: i32, v: i32, n: bool) -> bool {
        self.0.borrow_mut().push((id, v, n));
        true
    }
    fn get_register_val(&self, id: i32) -> i32 {
        id * 10
    }
    fn clear_register_val(&self, _: i32, _: bool) {}
    fn has_register_val(&self, _: i32) -> bool {
        true
    }
    fn set_register_float(&self, _: u32, _: f32, _: bool) -> bool {
        true
    }
    fn get_register_float(&self, _: u32) -> f32 {
        0.0
    }
}
/// An update target that answers SndRegisterSet with `Regs`.
struct UpdTarget(Rc<Regs>);
impl framework::Object for UpdTarget {
    framework::interfaces! { UpdTarget {
        id av_audio::audio_event_handler::IID_IGZ_SND_REGISTER_SET => |s| framework::answer!(dyn sound::SndRegisterSet, s.0.clone()),
    } }
}
impl sound::interfaces::SndUpdateTarget for UpdTarget {
    fn update(&self, _: i32) -> bool {
        true
    }
}

#[test]
fn update_target_slots_feed_enum_func_update_min_max_distances() {
    let regs = Rc::new(Regs::default());
    let t: Rc<dyn HObj> = Rc::new(SndUpdateTargetSlots(Rc::new(UpdTarget(regs.clone()))));
    assert!(enum_func_update_min_max_distances(&*t, 0, 0));
    // Register 32 is written back with its own value, notification on.
    assert_eq!(*regs.0.borrow(), vec![(32, 320, false)]);
    // A target without a register set is left alone.
    let r = t.vcall(0x0, &[A::I(0x1234), A::Out]);
    assert!(r.obj.is_none() && r.i == 0);
}

#[test]
fn ms2_com_slots_post_msg_arg_with_flag() {
    let fake = Rc::new(FakeMs2::default());
    let s = Ms2ComSlots(fake.clone());
    let m = StandardMessage::new();
    m.set_type(<msg::ExclusionList as MessageId>::ID);
    let r = s.vcall(0x20, &[VArg::Msg(m), VArg::I(0)]);
    assert_eq!(r.i, 1);
    assert_eq!(*fake.posted.borrow(), vec![(0x0a61_1b34, false)]);
}

#[test]
#[should_panic(expected = "only calls MessagePost")]
fn ms2_com_slots_unmapped_slot_is_loud() {
    Ms2ComSlots(Rc::new(FakeMs2::default())).vcall(0x90, &[]);
}

#[test]
fn new_message_is_a_fresh_standard_message() {
    let e = AudioPrefsEnvFace::new("GameData/".into());
    assert_eq!(e.data_dir(), "GameData/");
    assert!(e.win_location_saver().is_none());
    assert!(!e.file_exists("/nonexistent/sc4/file"));
}

#[test]
fn audio_prefs_copies_the_record_and_writes_changes_back() {
    let prefs = Rc::new(Prefs(RefCell::new((0..0x1734u32).map(|i| (i * 7).trunc::<u8>()).collect())));
    ctx().set_preferences(Some(prefs.clone() as Rc<av_iface::app::Preferences>));
    let e = AudioPrefsEnvFace::new(String::new());
    let a = e.audio_prefs();
    // The block is the record's bytes from 4 up to 0x6c.
    assert_eq!(a.borrow().raw[..], prefs.bytes()[4..4 + 0x68]);
    // A write by the dialog reaches the record at the next call, which reloads it.
    a.borrow_mut().raw[0x10] ^= 0x5a;
    let want = a.borrow().raw[0x10];
    let b = e.audio_prefs();
    assert!(Rc::ptr_eq(&a, &b));
    assert_eq!(prefs.bytes()[4 + 0x10], want);
    // A change made to the record elsewhere is not overwritten by a stale copy.
    prefs.bytes_mut()[4 + 0x11] = 0x77;
    let c = e.audio_prefs();
    assert_eq!(c.borrow().raw[0x11], 0x77);
    ctx().set_preferences(None);
}

#[test]
fn dialog_services_map_to_the_port() {
    let e = AudioPrefsEnvFace::new(String::new());
    // new WinBtn(): a button face.
    let b = e.new_win_btn();
    let any: Rc<dyn Any> = b.clone();
    assert_eq!(
        any.downcast::<super::super::sound_prefs_slots::WinObj>().ok().unwrap().face,
        super::super::sound_prefs_slots::Face::Btn
    );
    // No window manager and no UI script service: no service and no window.
    av_win::services::set_wm(None);
    assert!(e.win_mgr().is_none());
    assert!(e.create_window_from_script(0, 0x96a0_06b0, 0xca53_f06e, None, 0xea53_f5db, 0x5386_d516).is_none());
}

/// A resource manager that only knows the audio playlist exemplar.
struct PlaylistRm(Rc<av_lib::sc_res_exemplar::ResExemplar>);
impl ::av_res::exemplar_cache::PersistResourceManagerSlots for PlaylistRm {
    fn get_resource(&self, key: &av_iface::PersistResourceKey, iid: u32) -> Option<framework::DynObj> {
        assert_eq!((key.type_id, key.group_id, iid), (0x6534_284a, 0xca25_875d, 0xa521_60f5));
        (key.instance_id == 0x2a5e_5854).then(|| framework::answer!(dyn av_iface::ResExemplarInterface, self.0.clone()))
    }
    fn db_segment_keys(&self, _: u32) -> Option<Vec<av_iface::PersistResourceKey>> {
        unreachable!()
    }
    fn save_resource(
        &self,
        _: &Rc<dyn av_iface::PersistResourceInterface>,
        _: &av_iface::PersistResourceKey,
        _: Option<&Rc<dyn av_iface::PersistDBSegment>>,
    ) -> bool {
        unreachable!()
    }
    fn find_db_segment_by_id(&self, _: u32) -> Option<Rc<dyn av_iface::PersistDBSegment>> {
        unreachable!()
    }
    fn find_db_segment_for_key(&self, _: &av_iface::PersistResourceKey) -> Option<Rc<dyn av_iface::PersistDBSegment>> {
        unreachable!()
    }
    fn force_garbage_collection(&self) -> bool {
        unreachable!()
    }
    fn get_available_resource_list(
        &self,
        _: Option<&dyn Fn(&av_iface::PersistResourceKey) -> bool>,
    ) -> Option<Vec<av_iface::PersistResourceKey>> {
        unreachable!()
    }
    fn get_available_resource_list_for_type(&self, _: u32) -> Option<Vec<av_iface::PersistResourceKey>> {
        unreachable!()
    }
    fn get_new_resource(&self, _: &av_iface::PersistResourceKey, _: u32) -> Option<framework::DynObj> {
        unreachable!()
    }
    fn get_private_resource(&self, _: &av_iface::PersistResourceKey, _: u32) -> Option<framework::DynObj> {
        unreachable!()
    }
    fn register_db_segment_back(&self, _: &Rc<dyn av_iface::PersistDBSegment>) -> bool {
        unreachable!()
    }
    fn test_for_key(&self, _: &av_iface::PersistResourceKey) -> bool {
        unreachable!()
    }
    fn unregister_db_segment(&self, _: &Rc<dyn av_iface::PersistDBSegment>) -> bool {
        unreachable!()
    }
}

/// The production dialog env reads the playlist exemplar through the resource manager, and the playlist is filled from the exemplar's property 0x8a5e7b50 + n (two u32s: label, file; the third stays 1).
/// Reads the resource with no null check, then the property holder, then each property by index. Before the fix the resource manager was `None` and this panicked with "`SL::spRM`" (B0006).
#[test]
fn production_env_reads_the_playlist_exemplar_through_sp_rm() {
    use av_audio::audio_preferences::{
        AUDIO_MODE_REGION, AudioPreferencesWinProc, PlaylistEntry, with_audio_mode_data,
    };
    let ex = av_lib::sc_res_exemplar::ResExemplar::new();
    let h = av_iface::ResExemplarInterface::as_isc_property_holder(&*ex).unwrap();
    av_lib::property::PropertyHelp::set_property_value_uint32_array(&*h, 0x8a5e_7b50 + 3, &[0x11, 0x22]);
    ctx().set_rm(Some(Rc::new(::av_res::exemplar_cache::SpRm(Rc::new(PlaylistRm(ex))))));
    av_audio::audio_preferences::set_env(Some(Rc::new(AudioPrefsEnvFace::new(String::new()))));
    with_audio_mode_data(|d| {
        d[0].exemplar_instance = 0x2a5e_5854;
        d[0].playlist.clear();
    });
    AudioPreferencesWinProc::read_playlist_info_from_exemplar(AUDIO_MODE_REGION);
    let got = with_audio_mode_data(|d| d[0].playlist.clone());
    av_audio::audio_preferences::set_env(None);
    ctx().set_rm(None);
    assert_eq!(got.len(), 1);
    assert_eq!((got[0].label_instance, got[0].file_instance, got[0].third), (0x11, 0x22, 1));
    assert_ne!(got[0], PlaylistEntry::default());
}

/// `<tmp>/Radio/Stations/{Mayor, Region}` with the call-sign files of the game's two stations
/// (Radio/Stations/Mayor/kmay.id, Region/krgn.id in the install) and two songs each.
fn radio_tree(tag: &str) -> std::path::PathBuf {
    let root = std::env::temp_dir().join(format!("sc4app_radio_{tag}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    for (dir, sign) in [("Mayor", "kmay"), ("Region", "krgn")] {
        let st = root.join("Radio/Stations").join(dir);
        std::fs::create_dir_all(st.join("Music")).unwrap();
        std::fs::write(st.join(format!("{sign}.id")), b"").unwrap();
        for i in 0..2 {
            std::fs::write(st.join(format!("Music/{sign}{i}.mp3")), b"").unwrap();
        }
    }
    root
}

/// A handler whose radio pointer is the radio slot face over `radio`.
fn handler_with_radio(radio: &Rc<sound::radio::radio::Radio>) -> av_audio::audio_event_handler::AudioEventHandler {
    av_audio::audio_event_handler::set_env(Some(Rc::new(AudioEventHandlerEnvFace::new(
        sound::gzsound::sys::SndSys::new(),
    ))));
    let h = av_audio::audio_event_handler::AudioEventHandler::new();
    *h.radio.borrow_mut() = Some(Rc::new(RadioSlots(radio.clone())) as Rc<dyn HObj>);
    h
}

fn deliver(h: &av_audio::audio_event_handler::AudioEventHandler, m: &Rc<StandardMessage>) -> bool {
    let m: MessageRef = m.clone();
    framework::message2::MessageTarget2Interface::do_message(h, &m)
}

/// B0392: the city's radio. When an established city opens, the city init/shutdown handler posts the radio-station message with data1 0. The radio message handler turns data1 0 into a station change to "kmay" and data1 1 (the region) into "krgn".
/// Through the radio slot face the station actually changes. Before B0392 the handler had no radio, so the region's station kept playing in the city.
#[test]
fn radio_station_message_switches_between_mayor_and_region() {
    let root = radio_tree("station");
    let radio = sound::radio::radio::Radio::new();
    radio.set_radio_directory(&format!("{}/Radio/", root.display()));
    let h = handler_with_radio(&radio);
    let station_msg = |data1: u64| {
        let m = StandardMessage::new();
        m.set_type(<msg::RadioStation as MessageId>::ID);
        m.set_data(1, data1);
        m
    };
    assert!(deliver(&h, &station_msg(1)));
    assert_eq!(&radio.get_current_station_call_sign().unwrap(), b"krgn");
    // Entering the city: the mayor station.
    assert!(deliver(&h, &station_msg(0)));
    assert_eq!(&radio.get_current_station_call_sign().unwrap(), b"kmay");
    // Back to the region.
    assert!(deliver(&h, &station_msg(1)));
    assert_eq!(&radio.get_current_station_call_sign().unwrap(), b"krgn");
    av_audio::audio_event_handler::set_env(None);
    let _ = std::fs::remove_dir_all(&root);
}

/// B0392: `UpdateExclusionList` posts the exclusion message once per mode (data1 0 for mayor, 1 for region), with the mode's song list in Void2 and Data3.
/// The handler passes that list to the station as its modifier list, and sets the playlist mode to 1 when Data3 is at least 1, otherwise 2.
#[test]
fn exclusion_list_message_reaches_the_station() {
    let root = radio_tree("exclusion");
    let radio = sound::radio::radio::Radio::new();
    radio.set_radio_directory(&format!("{}/Radio/", root.display()));
    // The intended order: Init posts the lists, then `turn_on(true)` (music on) sets up the disk stations, so the lists arrive afterwards.
    // Getting a station by name does not set the stations up itself, so with the music off the lists are dropped too.
    radio.turn_on(true);
    let h = handler_with_radio(&radio);
    let songs = Rc::new(RefCell::new(vec!["kmay1.mp3".to_string()]));
    let m = StandardMessage::new();
    m.set_type(<msg::ExclusionList as MessageId>::ID);
    m.set_data(1, 0);
    m.set_data(3, 1);
    m.set_void_object(2, Some(av_iface::AudioExclusionList::new(songs.clone()) as Rc<dyn framework::Object>));
    assert!(deliver(&h, &m));
    let kmay = radio.get_station_by_name("kmay").unwrap();
    assert_eq!(kmay.modifier_list(), vec!["kmay1.mp3".to_string()]);
    assert_eq!(kmay.playlist_mode(), 1);
    // The region station is untouched.
    assert!(radio.get_station_by_name("krgn").unwrap().modifier_list().is_empty());
    av_audio::audio_event_handler::set_env(None);
    let _ = std::fs::remove_dir_all(&root);
}
