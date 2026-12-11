use super::*;
use av_iface::app::PreferencesBytesInterface;
use av_iface::prelude::ctx;
use sound::gzsound::sys::SndSys;
use std::cell::{Ref, RefMut};

/// A preferences view with just the byte block.
struct Prefs(RefCell<Vec<u8>>);
impl PreferencesBytesInterface for Prefs {
    fn bytes_mut(&self) -> RefMut<'_, [u8]> {
        RefMut::map(self.0.borrow_mut(), |v| &mut v[..])
    }
    fn bytes(&self) -> Ref<'_, [u8]> {
        Ref::map(self.0.borrow(), |v| &v[..])
    }
}

fn prefs(b4: u8, vol: i32) -> Rc<Prefs> {
    let mut v = vec![0u8; 0x40];
    v[4] = b4;
    v[8..12].copy_from_slice(&vol.to_le_bytes());
    Rc::new(Prefs(RefCell::new(v)))
}

#[test]
fn aems_services_preferences() {
    let f = AemsServicesFace::new(SndSys::new());
    ctx().set_preferences(Some(prefs(1, 100)));
    assert_eq!(f.preferences_sound(), (true, 100));
    ctx().set_preferences(Some(prefs(0, -5)));
    assert_eq!(f.preferences_sound(), (false, -5));
    ctx().set_preferences(None);
}

/// Init and Shutdown test the sound system pointer: without a sound engine, nothing is registered and nothing is looked up again on unregister.
#[test]
fn aems_handler_without_a_sound_system_is_skipped() {
    let f = AemsServicesFace::with_lookup(Box::new(|| None));
    let aems = AudioAEMSEventSystem::new();
    f.register_snd_event_handler(&aems);
    assert!(f.handlers.borrow().is_empty());
    f.unregister_snd_event_handler(&aems);
    // The framework lookup: no engine booted on this thread.
    let g = AemsServicesFace::from_framework();
    assert!((g.sys)().is_none());
    g.register_snd_event_handler(&aems);
    assert!(g.handlers.borrow().is_empty());
}

#[test]
fn aems_handler_registers_once_and_unregisters() {
    let f = AemsServicesFace::new(SndSys::new());
    let aems = AudioAEMSEventSystem::new();
    f.register_snd_event_handler(&aems);
    f.register_snd_event_handler(&aems);
    assert_eq!(f.handlers.borrow().len(), 1);
    f.unregister_snd_event_handler(&aems);
    assert!(f.handlers.borrow().is_empty());
    // Unregistering twice is a no-op.
    f.unregister_snd_event_handler(&aems);
}

#[test]
fn aems_handler_ignores_other_events() {
    let h = AemsHandler(AudioAEMSEventSystem::new());
    let e = SndEvent::new();
    e.set_msg_type(0x1234);
    assert!(!h.do_event(&e));
    assert!(framework::Object::by_id(Rc::new(AemsHandler(h.0.clone())), 1).is_none());
    let face = EventFace(&e);
    e.set_data(0, 77);
    assert_eq!((face.event_type(), face.data_value()), (0x1234, 77));
}

// ---- the ambience manager's environment ----

fn manager() -> Rc<av_audio::audio_ambience_manager::AudioAmbienceManager> {
    av_audio::audio_ambience_manager::AudioAmbienceManager::new()
}

#[test]
fn manager_sound_handler_forwards_do_event() {
    let mgr = manager();
    let h = AmbienceManagerHandler(mgr);
    assert!(framework::Object::by_id(Rc::new(AmbienceManagerHandler(h.0.clone())), 1).is_none());
    // 0x2a5b69c0 (set master volume) answers false; an event without a player, too.
    let e = SndEvent::with_data(av_audio::audio_ambience_manager::EV_SET_MASTER_VOLUME, 50, 0, 0, 0);
    assert!(!h.do_event(&e));
    assert!(!h.do_event(&SndEvent::with_data(0x4a2c_0389, 0, 0, 0, 0)));
}

#[test]
fn manager_snd_sys_registers_the_handler_once_and_unregisters() {
    use av_audio::audio_ambience_manager::AmbienceMgrSndSys;
    let sys = SndSys::new();
    let f = AmbienceMgrSndSysFace { sys, handlers: RefCell::new(HashMap::default()) };
    let mgr = manager();
    assert!(f.register_event_handler(&mgr));
    assert!(f.register_event_handler(&mgr));
    assert_eq!(f.handlers.borrow().len(), 1);
    assert!(f.unregister_event_handler(&mgr));
    assert!(f.handlers.borrow().is_empty());
    assert!(!f.unregister_event_handler(&mgr));
    let e = f.event_create(0xea45_1903, 1, 2, 3, 4).expect("event");
    // The answers are the sound system's own (it is not running here): the calls go through.
    let direct = f.sys.post_event_data(0xca45_190f, 0, 0, 0, 0);
    assert_eq!(f.post_event_data(0xca45_190f, 0, 0, 0, 0), direct);
    assert!(!f.post_event(None));
    let _ = f.post_event(Some(&e));
}

#[test]
fn the_ambience_snd_sys_face_is_what_ctx_answers() {
    use av_audio::audio_ambience_manager as am;
    register_ambience_snd_sys(SndSys::new());
    assert!(ctx().service::<dyn am::AmbienceMgrSndSys>(am::SID_GZ_SND_SYS).is_some());
    ctx().remove_service(am::SID_GZ_SND_SYS);
}
