//! Behaviour tests of AudioSoundManager's start and stop: the service every one-shot and looped
//! game sound goes through. Through the test facade (World, the real bus, the sound system and
//! sound manager as `ctx()` service faces); the manager has no interface in av_api, so it is built
//! with its Create. The inventory is tests/BEHAVIOURS.md.

use framework::object::RoleLookup as _;

use std::cell::{Ref, RefCell, RefMut};
use std::rc::Rc;

use av_api::prelude::ctx;
use av_audio::audio_sound_manager::{
    AudioSoundManager, SID_SND_MGR, SID_SND_SYS, SoundManagerSndMgr, SoundManagerSndSys,
};
use av_testkit::api::*;
use av_testkit::original;
use sound::gzsound::event::SndEvent;
use sound::gzsound::sys::TargetEnumFn;
use sound::{SndEventHandler, SndInterface, SndUpdateTarget};

/// SndSysInterface as the manager calls it: records the registrations.
#[derive(Default)]
struct SndSys {
    calls: RefCell<Vec<String>>,
}
impl SoundManagerSndSys for SndSys {
    fn event_create(&self, _: u32, _: u32, _: u32, _: u32, _: u32, _: u32) -> Option<Rc<SndEvent>> {
        None
    }
    fn post_event(&self, _: Option<&Rc<SndEvent>>) -> bool {
        false
    }
    fn register_event_handler(&self, _: Rc<dyn SndEventHandler>) -> bool {
        self.calls.borrow_mut().push("handler".into());
        true
    }
    fn unregister_event_handler(&self, _: &Rc<dyn SndEventHandler>) -> bool {
        self.calls.borrow_mut().push("unhandler".into());
        true
    }
    fn register_target(&self, _: Rc<dyn SndUpdateTarget>, interval: u32) -> bool {
        self.calls.borrow_mut().push(format!("target {interval}"));
        true
    }
    fn unregister_target(&self, _: &Rc<dyn SndUpdateTarget>) -> bool {
        self.calls.borrow_mut().push("untarget".into());
        true
    }
    fn enumerate_targets(&self, _: &mut TargetEnumFn<'_>) -> bool {
        true
    }
    fn panic(&self) {
        self.calls.borrow_mut().push("panic".into());
    }
}

struct SndMgr;
impl SoundManagerSndMgr for SndMgr {
    fn get_sound(&self, _: u32, _: u32, _: u32) -> Option<Rc<dyn SndInterface>> {
        None
    }
}

/// The preferences block: whether sound is on, and the volume.
struct Prefs(RefCell<Vec<u8>>);
impl PreferencesBytesInterface for Prefs {
    fn bytes_mut(&self) -> RefMut<'_, [u8]> {
        RefMut::map(self.0.borrow_mut(), |v| &mut v[..])
    }
    fn bytes(&self) -> Ref<'_, [u8]> {
        Ref::map(self.0.borrow(), |v| &v[..])
    }
}

/// A World over the game's .dat files (Init reads the tuning exemplar through `SL::spRM`); None
/// when the game is not installed.
fn world(ss: &Rc<SndSys>, mgr: bool, sound_on: u8, volume: u32) -> Option<World> {
    if !Dat::Game.installed() {
        return None;
    }
    let mut b = World::builder()
        .classes(av_audio::CLASSES)
        .bus()
        .resources(Dat::Game)
        .dat_readers()
        .service::<dyn SoundManagerSndSys>(SID_SND_SYS, ss.clone());
    if mgr {
        b = b.service::<dyn SoundManagerSndMgr>(SID_SND_MGR, Rc::new(SndMgr));
    }
    let w = b.build();
    let mut v = vec![0u8; 0x40];
    v[4] = sound_on;
    v[8..12].copy_from_slice(&volume.to_le_bytes());
    ctx().set_preferences(Some(Rc::new(Prefs(RefCell::new(v)))));
    Some(w)
}

/// Init takes the sound system and sound manager services, registers the manager as the sound system's event handler and as a 20 ms update target, subscribes its seven messages, and takes the master volume from the preferences (0 with sound off).
/// Every game sound plays through this manager and follows the player's volume setting.
#[test]
fn init_registers_with_the_sound_system_and_takes_the_preference_volume() {
    let init = original!(
        "cSC4AudioSoundManager::Init",
        "RegisterEventHandler, RegisterTarget(20), 7 AddNotification, the preferences' volume"
    );
    let ss = Rc::new(SndSys::default());
    let Some(w) = world(&ss, true, 1, 77) else { return };
    let m = AudioSoundManager::create();
    assert!(m.init(), "{init}");
    assert_eq!(*ss.calls.borrow(), ["handler", "target 20"], "{init}");
    assert_eq!(w.subscriptions(&m).len(), 7, "{init}");
    assert_eq!(m.get_master_volume(), 77, "{init}");

    let ss = Rc::new(SndSys::default());
    let Some(_w) = world(&ss, true, 0, 77) else { return };
    let m = AudioSoundManager::create();
    assert!(m.init(), "{init}");
    assert_eq!(m.get_master_volume(), 0, "sound off: {init}");
    ctx().set_preferences(None);
}

/// Init returns false when the sound manager service is unavailable, registering nothing, so the manager stays idle without audio.
#[test]
fn init_fails_without_the_sound_manager_service() {
    let init = original!("cSC4AudioSoundManager::Init", "false without cIGZSndMgr");
    let ss = Rc::new(SndSys::default());
    let Some(w) = world(&ss, false, 1, 77) else { return };
    let m = AudioSoundManager::create();
    assert!(!m.init(), "{init}");
    assert!(ss.calls.borrow().is_empty(), "{init}");
    assert!(w.subscriptions(&m).is_empty(), "{init}");
    ctx().set_preferences(None);
}

/// Shutdown stops all sounds, panics the sound system, unsubscribes the seven messages and removes both registrations.
/// No sound may outlive the audio services.
#[test]
fn shutdown_unregisters_and_unsubscribes() {
    let shutdown = original!("cSC4AudioSoundManager::Shutdown", "Panic, RemoveNotification x7, Unregister");
    let ss = Rc::new(SndSys::default());
    let Some(w) = world(&ss, true, 1, 50) else { return };
    let m = AudioSoundManager::create();
    assert!(m.init());
    ss.calls.borrow_mut().clear();
    assert!(m.shutdown(), "{shutdown}");
    assert_eq!(*ss.calls.borrow(), ["panic", "untarget", "unhandler"], "{shutdown}");
    assert!(w.subscriptions(&m).is_empty(), "{shutdown}");
    ctx().set_preferences(None);
}

/// SndMgrInterface backed by the real sound engine (track definitions of Sound.dat).
struct EngineSndMgr(Rc<sound::gzsound::mgr::SndMgrImpl>);
impl SoundManagerSndMgr for EngineSndMgr {
    fn get_sound(&self, id: u32, group: u32, iid: u32) -> Option<Rc<dyn SndInterface>> {
        self.0.get_sound(id, group, None, iid).and_then(|f| f.role::<dyn SndInterface>())
    }
}

/// When a one-shot game sound finishes, its completion stops it and it is removed from the manager's list, so regaining focus or unpausing the simulation does not replay it. Focus regain resumes only the sounds still listed.
/// Finished one-shots must be dropped because the player reports its real playback state; otherwise they would stay listed and all replay at once on focus regain (screams, crowds, whales).
#[test]
fn finished_one_shots_are_not_replayed_on_focus_regain() {
    let complete = original!(
        "cSC4AudioSoundManager::DoCompletionFunction",
        "the finished one-shot is stopped and removed; focus regain resumes only listed sounds"
    );
    let Some(cfg) = sound::engine::BootConfig::installed_game() else { return };
    sound::clock::set_manual(1_000);
    let eng = sound::engine::boot_with(&cfg).expect("sound engine");
    let ss = Rc::new(SndSys::default());
    let Some(_w) = world(&ss, true, 1, 100) else { return };
    let m = AudioSoundManager::create();
    assert!(m.init());
    *m.snd_mgr.borrow_mut() = Some(Rc::new(EngineSndMgr(eng.mgr.clone())));
    // 0x09dc2007: a one-shot track definition (no loop register).
    assert!(m.start_sound_now(0x09dc_2007, 0, 0), "{complete}");
    let snd = m.sound_list.borrow()[0].snd.borrow().clone().expect("the tSound's cIGZSnd");
    assert!(snd.is_playing());

    let mut out = vec![0.0f32; 2 * 882];
    for _ in 0..1_500 {
        if m.sound_list.borrow().is_empty() {
            break;
        }
        sound::clock::advance(20);
        eng.pump();
        sound::backend::mixer().render(&mut out, 2, 44_100);
    }
    assert!(m.sound_list.borrow().is_empty(), "the completion removed it: {complete}");

    let focus = |on| SndEvent::with_data(0x6a95_cba2, on, 0, 0, 0);
    assert!(m.handle_focus_change_event(&focus(0)));
    assert!(m.handle_focus_change_event(&focus(1)));
    assert!(m.sound_list.borrow().is_empty(), "{complete}");
    assert!(!snd.is_playing(), "focus regain did not replay it: {complete}");
    m.shutdown();
    eng.shutdown();
    ctx().set_preferences(None);
}
