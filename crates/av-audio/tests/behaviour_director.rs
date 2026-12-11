//! Behaviour tests of AudioCOMDirector's service members: what `PreAppShutdown` does with the
//! audio services `PostAppInit` stored, and the SFX accessors the other audio classes read them
//! through. The members are the director's own (no interface in av_api); the services are built
//! and initialised in a facade World. The inventory is tests/BEHAVIOURS.md.

use std::rc::Rc;

use av_audio::audio_com_director::get_audio_com_director;
use av_audio::audio_sound_manager::sfx;
use av_testkit::api::*;
use av_testkit::original;

const SERVICE_SCAPE_MANAGER: u32 = 0x49e5_0ba1;
const SID_SND_SYS: u32 = 600_755_104;
const SID_SND_MGR: u32 = 452_484_091;

struct SndSys;
impl SndSysInterface for SndSys {
    fn event_create(&self, _: u32, _: u32, _: u32, _: u32, _: u32, _: u32) -> Option<Rc<dyn SndEventStd>> {
        None
    }
    fn do_event(&self, _: &Rc<dyn SndEventStd>) -> bool {
        false
    }
}

struct SndMgr;
impl SndMgrInterface for SndMgr {
    fn set_system_snd_vol(&self, _: i32) {}
    fn get_system_snd_vol(&self) -> i32 {
        0
    }
    fn system_snd_id(&self, _: i32) -> u32 {
        0
    }
    fn set_system_snd_id(&self, _: i32, _: u32) {}
}

fn world() -> World {
    World::builder()
        .classes(av_audio::CLASSES)
        .bus()
        .service::<dyn SndSysInterface>(SID_SND_SYS, Rc::new(SndSys))
        .service::<dyn SndMgrInterface>(SID_SND_MGR, Rc::new(SndMgr))
        .build()
}

/// Behaviour: `PreAppShutdown` shuts down the services `PostAppInit` stored and releases them. The disaster fire handler, through its init/shutdown interface, unsubscribes its three messages. The scape manager leaves the framework, so its system service ID is no longer registered. Every member is null afterwards. Always true.
/// Why: the app quits with the sound engine still up, so the services must stop listening first.
#[test]
fn pre_app_shutdown_shuts_the_services_down_and_clears_them() {
    let shutdown = original!(
        "cSC4AudioCOMDirector::PreAppShutdown",
        "Shutdown and Release of +0x98, +0x90, +0xb0, +0xc0, +0xb8, +0xa0, +0xc8"
    );
    let w = world();
    let d = get_audio_com_director();
    let scape = av_audio::audio_scape_manager::AudioScapeManager::create();
    assert!(AudioScapeManagerInterface::init(&*scape));
    let fire = av_audio::audio_event_handler_disaster_fire::AudioEventHandlerDisasterFire::create();
    assert!(framework::init_shutdown::InitShutdown::init(&*fire));
    assert_eq!(w.subscriptions(&fire).len(), 3, "the fire handler listens after Init");
    // The sem manager is left out of shutdown: its shutdown dereferences a hit-sem service that its init takes. That init is not implemented here, so a manager that was never initialised would crash on shutdown.
    *d.scape_manager.borrow_mut() = Some(scape.clone());
    *d.disaster_fire_handler.borrow_mut() = Some(fire.clone());
    assert!(w.service::<dyn AudioScapeManagerInterface>(SERVICE_SCAPE_MANAGER).is_some());

    assert!(d.pre_app_shutdown(), "{shutdown}");
    assert!(w.subscriptions(&fire).is_empty(), "the fire handler is shut down: {shutdown}");
    assert!(
        w.service::<dyn AudioScapeManagerInterface>(SERVICE_SCAPE_MANAGER).is_none(),
        "the scape manager is shut down: {shutdown}"
    );
    assert!(d.disaster_fire_handler.borrow().is_none() && d.scape_manager.borrow().is_none(), "{shutdown}");
    assert!(d.pre_app_shutdown(), "nothing left: still true ({shutdown})");
}

/// `SFX::SoundManager()`, `SFX::Listener()` and `SFX::AmbienceManager()` return the director's sound manager, listener and ambience manager fields, which are null until `PostAppInit` stores them.
/// Each fetches the director, adds a reference to the member and releases it again.
/// Why: the emanation models, the ambience layers and the event handler reach the other audio services only through these.
#[test]
fn sfx_accessors_answer_the_director_members() {
    let accessors = original!("SFX::SoundManager", "GetSC4AudioCOMDirector()+0xb8");
    let _w = world();
    let d = get_audio_com_director();
    *d.sound_manager.borrow_mut() = None;
    *d.listener.borrow_mut() = None;
    *d.ambience_manager.borrow_mut() = None;
    assert!(
        sfx::sound_manager().is_none() && sfx::listener().is_none() && sfx::ambience_manager().is_none(),
        "{accessors}"
    );
    let sm = av_audio::audio_sound_manager::AudioSoundManager::create();
    let listener = av_audio::audio_listener::AudioListener::create();
    let ambience = av_audio::audio_ambience_manager::AudioAmbienceManager::create();
    *d.sound_manager.borrow_mut() = Some(sm.clone());
    *d.listener.borrow_mut() = Some(listener.clone());
    *d.ambience_manager.borrow_mut() = Some(ambience.clone());
    assert!(Rc::ptr_eq(&sfx::sound_manager().unwrap(), &sm), "{accessors}");
    assert!(Rc::ptr_eq(&sfx::listener().unwrap(), &listener), "{accessors}");
    assert!(Rc::ptr_eq(&sfx::ambience_manager().unwrap(), &ambience), "{accessors}");
    *d.sound_manager.borrow_mut() = None;
    *d.listener.borrow_mut() = None;
    *d.ambience_manager.borrow_mut() = None;
}
