//! Behaviour tests of AudioAmbienceManager: the service that keeps the city's ambience layers
//! (traffic hum, birds, crowds) and the occupant sounds in step with the camera, the city and the
//! app's focus. Through the test facade (World, the real bus, typed messages, fakes by interface);
//! the manager has no interface in av_api, so it is built with its Create. The inventory is
//! tests/BEHAVIOURS.md.

use av_api::msg::{self, MessageId};
use std::cell::RefCell;
use std::rc::Rc;

use av_audio::audio_ambience_layer::AmbienceSndEvent;
use av_audio::audio_ambience_manager::{AmbienceLayerSlots, AmbienceMgrSndSys, AudioAmbienceManager};
use av_testkit::api::*;
use av_testkit::{Msg, original};

const SID_SCAPE_MANAGER: u32 = 0x49e5_0ba1;
const SID_SND_SYS: u32 = 0x23ce_cba0;
/// The ambience manager's system service id.
const SID_AMBIENCE_MANAGER: u32 = 0xaa12_f911;

#[derive(Default)]
struct Scape;
impl Object for Scape {}
impl FakeAudioScapeManagerInterface for Scape {}

/// The SndSysInterface face: records the handler registration.
#[derive(Default)]
struct SndSys {
    calls: RefCell<Vec<&'static str>>,
}
impl Object for SndSys {}
impl AmbienceMgrSndSys for SndSys {
    fn post_event_data(&self, _: u32, _: u32, _: u32, _: u32, _: u32) -> bool {
        true
    }
    fn register_event_handler(&self, _: &AudioAmbienceManager) -> bool {
        self.calls.borrow_mut().push("register");
        true
    }
    fn unregister_event_handler(&self, _: &AudioAmbienceManager) -> bool {
        self.calls.borrow_mut().push("unregister");
        true
    }
    fn event_create(&self, _: u32, _: u32, _: u32, _: u32, _: u32) -> Option<Rc<dyn AmbienceSndEvent>> {
        None
    }
    fn post_event(&self, _: Option<&Rc<dyn AmbienceSndEvent>>) -> bool {
        false
    }
}

/// A layer that records Pause and Shutdown.
#[derive(Default)]
struct Layer {
    calls: RefCell<Vec<String>>,
}
impl Object for Layer {}
impl AmbienceLayerSlots for Layer {
    fn shutdown(&self) -> bool {
        self.calls.borrow_mut().push("shutdown".into());
        true
    }
    fn set_score_master_volume(&self, _: u32) {}
    fn handle_occupant(&self, _: Option<&Rc<dyn OccupantInterface>>) -> bool {
        false
    }
    fn pause(&self, paused: bool) {
        self.calls.borrow_mut().push(format!("pause {}", u8::from(paused)));
    }
    fn handle_cell(&self, _: i32, _: i32) -> bool {
        false
    }
    fn begin_update(&self, _: &GridRect<f32>) {}
    fn update(&self, _: u32, _: &mut Vector3, _: &mut Vector3) {}
    fn end_update(&self) {}
}

fn world(scape: bool, snd: Option<Rc<SndSys>>) -> World {
    let mut b = World::builder().classes(av_audio::CLASSES).bus();
    if scape {
        b = b.service::<dyn AudioScapeManagerInterface>(SID_SCAPE_MANAGER, Rc::new(Scape));
    }
    if let Some(s) = snd {
        b = b.service::<dyn AmbienceMgrSndSys>(SID_SND_SYS, s);
    }
    b.build()
}

/// The 12 messages Init subscribes, in its order.
fn subscribed() -> Vec<u32> {
    vec![
        <msg::CityPostInit as MessageId>::ID,
        <msg::CityPreShutdown as MessageId>::ID,
        <msg::ListenerMoved as MessageId>::ID,
        <msg::OccupantInserted as MessageId>::ID,
        <msg::OccupantMoved as MessageId>::ID,
        <msg::OccupantRemoved as MessageId>::ID,
        <msg::LotConditionChanged as MessageId>::ID,
        <msg::LotStateChanged as MessageId>::ID,
        <msg::AutomatonCallback as MessageId>::ID,
        <msg::ExemplarChanged as MessageId>::ID,
        <msg::RailwayCrossing as MessageId>::ID,
        <msg::AppFocus as MessageId>::ID,
    ]
}

/// Init registers the manager as a system service, takes the scape manager and the sound system, registers itself as the sound system's event handler, subscribes its 12 messages and creates the industrial occupant filter `0x4a401ba7` through COM; then returns true.
/// Why: without the subscriptions the ambience never hears of the city, the occupants or the camera, and without the handler the freshness scores never play.
#[test]
fn init_takes_the_services_and_subscribes_the_twelve_messages() {
    let init = original!(
        "cSC4AudioAmbienceManager::Init",
        "AddSystemService, the scape manager and cIGZSndSys, RegisterEventHandler, 12 AddNotification, filter 0x4a401ba7"
    );
    let snd = Rc::new(SndSys::default());
    let w = world(true, Some(snd.clone()));
    let m = AudioAmbienceManager::create();
    assert!(m.init(), "{init}");
    assert!(w.system_services().contains(&SID_AMBIENCE_MANAGER), "the system service: {init}");
    assert_eq!(*snd.calls.borrow(), ["register"], "the sound event handler: {init}");
    let mut got = w.subscriptions(&m);
    let mut want = subscribed();
    got.sort_unstable();
    want.sort_unstable();
    assert_eq!(got, want, "the 12 messages: {init}");
    assert!(m.ambience_filter.borrow().is_some(), "the filter 0x4a401ba7 from GZCOM: {init}");
    assert_eq!(u8::from(m.is_enabled()), 1, "{init}");
}

/// Init returns false without the scape manager or without the sound system, and subscribes nothing in that case.
/// Why: the game runs without sound (no sound system service) and the manager must stay idle.
#[test]
fn init_fails_without_the_scape_manager_or_the_sound_system() {
    let init = original!("cSC4AudioAmbienceManager::Init", "false without +0x30 or +0x38");
    for (scape, snd) in [(false, true), (true, false)] {
        let w = world(scape, snd.then(|| Rc::new(SndSys::default())));
        let m = AudioAmbienceManager::create();
        assert!(!m.init(), "scape {scape} snd {snd}: {init}");
        assert!(w.subscriptions(&m).is_empty(), "{init}");
    }
}

/// Losing the app's focus sets the stage to 4 and pauses every ambience layer, so nothing updates; regaining focus sets the stage to 1 and resumes them.
/// Why: the ambience must go quiet while the player is in another app.
#[test]
fn focus_loss_pauses_every_layer_and_focus_back_resumes() {
    let focus = original!("cSC4AudioAmbienceManager::_HandleFocusChange", "Data1 0: stage 4 and Pause(true)");
    let snd = Rc::new(SndSys::default());
    let w = world(true, Some(snd));
    let m = AudioAmbienceManager::create();
    assert!(m.init());
    let layers: Vec<Rc<Layer>> = (0..2).map(|_| Rc::new(Layer::default())).collect();
    for l in &layers {
        m.layers.borrow_mut().push_back(l.clone() as Rc<dyn AmbienceLayerSlots>);
    }
    w.send(<msg::AppFocus as MessageId>::ID, Msg::new().data(1, 0));
    assert_eq!(m.stage(), 4, "{focus}");
    w.send(<msg::AppFocus as MessageId>::ID, Msg::new().data(1, 1));
    assert_eq!(m.stage(), 1, "{focus}");
    for l in &layers {
        assert_eq!(*l.calls.borrow(), ["pause 1", "pause 0"], "{focus}");
    }
}

/// On the city's pre-shutdown, the manager clears the flag Init set, removes itself from tick, and shuts down and drops every layer.
/// Shutdown then removes the system service, unregisters the sound handler and unsubscribes the 12 messages.
/// Why: the layers hold the city's sounds; a new city builds its own.
#[test]
fn city_pre_shutdown_drops_the_layers_and_shutdown_unsubscribes() {
    let pre = original!("cSC4AudioAmbienceManager::_HandleShutdownMessage", "_RemoveAllLayers");
    let shutdown = original!("cSC4AudioAmbienceManager::Shutdown", "UnregisterEventHandler, RemoveNotification x12");
    let snd = Rc::new(SndSys::default());
    let w = world(true, Some(snd.clone()));
    let m = AudioAmbienceManager::create();
    assert!(m.init());
    let layer = Rc::new(Layer::default());
    m.layers.borrow_mut().push_back(layer.clone() as Rc<dyn AmbienceLayerSlots>);
    w.send(<msg::CityPreShutdown as MessageId>::ID, Msg::new());
    assert_eq!(*layer.calls.borrow(), ["shutdown"], "{pre}");
    assert!(m.layers.borrow().is_empty(), "{pre}");
    assert_eq!(u8::from(m.is_enabled()), 0, "{pre}");

    assert!(m.shutdown(), "{shutdown}");
    assert_eq!(*snd.calls.borrow(), ["register", "unregister"], "{shutdown}");
    assert!(w.subscriptions(&m).is_empty(), "{shutdown}");
    assert!(!w.system_services().contains(&SID_AMBIENCE_MANAGER), "{shutdown}");
}
