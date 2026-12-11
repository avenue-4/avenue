//! Behaviour tests of AudioScapeManager: the layers of grouped sound sources (fires,
//! construction sites) and the sound each group plays for its number of instances. Through the
//! test facade only (docs/CONTRACT-TESTS.md); the inventory is tests/BEHAVIOURS.md.

use std::cell::RefCell;
use std::rc::Rc;

use av_testkit::api::*;
use av_testkit::original;
use framework::cast::*;

const CLSID_SCAPE_MANAGER: u32 = 0x29e2_797f;
const SERVICE_SCAPE_MANAGER: u32 = 0x49e5_0ba1;
const SID_SND_SYS: u32 = 600_755_104;
const SID_SND_MGR: u32 = 452_484_091;
/// Event ids posted when a group's sound starts and when it stops.
const EV_START: u32 = 0xea45_1903;
const EV_VOLUME: u32 = 0x4a45_1915;
const EV_STOP: u32 = 0x6a45_1908;
const LAYER: u32 = 0x1234;
const SMALL: u32 = 0x29dc_19ef;
const LARGE: u32 = 0x09dc_19a2;

/// SndSysInterface that records PostEvent(id, d1, d2, d3, d4).
#[derive(Default)]
struct SndSys {
    posted: RefCell<Vec<(u32, u32, u32)>>,
}
impl SndSysInterface for SndSys {
    fn event_create(&self, _: u32, _: u32, _: u32, _: u32, _: u32, _: u32) -> Option<Rc<dyn SndEventStd>> {
        None
    }
    fn do_event(&self, _: &Rc<dyn SndEventStd>) -> bool {
        false
    }
    /// Only the start, volume and stop events (the position updates of
    /// `tGroup::UpdatePositions` are not what these tests check).
    fn post_event_data(&self, id: u32, d1: u32, d2: u32, _d3: u32, _d4: u32) -> bool {
        if [EV_START, EV_VOLUME, EV_STOP].contains(&id) {
            self.posted.borrow_mut().push((id, d1, d2));
        }
        true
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

fn scape(ss: &Rc<SndSys>) -> (World, Rc<dyn AudioScapeManagerInterface>) {
    let w = World::builder()
        .classes(av_audio::CLASSES)
        .service::<dyn SndSysInterface>(SID_SND_SYS, ss.clone())
        .service::<dyn SndMgrInterface>(SID_SND_MGR, Rc::new(SndMgr))
        .build();
    let m = w.create::<dyn AudioScapeManagerInterface>(CLSID_SCAPE_MANAGER).expect("cISC4AudioScapeManager");
    (w, m)
}

/// Init takes the sound system and sound manager from the framework and returns false if either is missing.
/// It then registers the scape manager as system service 0x49e50ba1, the one the fire and event handlers look up, and registers it for ticking.
/// Why: without the service, the "Fires" layer and the construction sounds have no scape manager.
#[test]
fn init_registers_the_system_service() {
    let init = original!(
        "cSC4AudioScapeManager::Init",
        "cIGZSndSys and cIGZSndMgr from the framework, then AddSystemService(this)"
    );
    let ss = Rc::new(SndSys::default());
    let (w, m) = scape(&ss);
    assert!(w.service::<dyn AudioScapeManagerInterface>(SERVICE_SCAPE_MANAGER).is_none(), "{init}");
    assert!(m.init(), "{init}");
    assert!(w.service::<dyn AudioScapeManagerInterface>(SERVICE_SCAPE_MANAGER).is_some(), "{init}");

    let bare = World::builder().classes(av_audio::CLASSES).build();
    let alone = bare.create::<dyn AudioScapeManagerInterface>(CLSID_SCAPE_MANAGER).expect("cISC4AudioScapeManager");
    assert!(!alone.init(), "no cIGZSndSys: {init}");
}

/// A group plays the layer's sound whose [min, max] range holds its instance count: the first fire starts the small crackle, and the tenth stops it and starts the large one; removing one goes back to the small one.
/// Each start posts the start event with the sound id and handle, then the volume; each stop posts the stop event for that handle.
/// Why: a big fire should sound bigger than a small one, so the switch happens at the registered counts.
#[test]
fn a_group_plays_the_sound_of_its_instance_count() {
    let handle =
        original!("cSC4AudioScapeManager::tGroup::HandleSound", "min <= count <= max starts the sound, else stops it");
    let start = original!("PostStart", "PostEvent 0xea451903 (sound, handle), then 0x4a451915");
    let stop = original!("cSC4AudioScapeManager::tGroup::_Stop", "PostEvent 0x6a451908 (handle)");
    let ss = Rc::new(SndSys::default());
    let (_w, m) = scape(&ss);
    assert!(m.init());
    assert!(m.create_layer(&EngineString::from("Fires"), LAYER, 0, 100.0));
    assert!(m.register_layer_sound(LAYER, SMALL, true, 0, 1, 9));
    assert!(m.register_layer_sound(LAYER, LARGE, true, 0, 10, 49));
    let at = |i: u32| Vector3 { x: i.to_f32_lossy(), y: 0.0, z: 0.0 };

    assert!(m.insert_instance(LAYER, 1, &at(1), 0.0));
    let posted = ss.posted.borrow().clone();
    assert_eq!(posted.len(), 2, "{start}");
    assert_eq!((posted[0].0, posted[0].1), (EV_START, SMALL), "one fire: {handle} / {start}");
    let small_handle = posted[0].2;
    assert_eq!((posted[1].0, posted[1].1), (EV_VOLUME, small_handle), "{start}");

    for i in 2..=9 {
        m.insert_instance(LAYER, i, &at(i), 0.0);
    }
    assert_eq!(ss.posted.borrow().len(), 2, "still the small crackle up to nine: {handle}");
    ss.posted.borrow_mut().clear();
    m.insert_instance(LAYER, 10, &at(10), 0.0);
    let posted = ss.posted.borrow().clone();
    assert_eq!(posted[0], (EV_STOP, small_handle, 0), "the tenth stops the small one: {stop}");
    assert_eq!((posted[1].0, posted[1].1), (EV_START, LARGE), "and starts the large one: {start}");

    ss.posted.borrow_mut().clear();
    assert!(m.remove_instance(LAYER, 10));
    let ids: Vec<(u32, u32)> = ss.posted.borrow().iter().map(|p| (p.0, p.1)).collect();
    assert!(ids.contains(&(EV_START, SMALL)), "back to nine: {handle}");
    assert!(ids.iter().any(|p| p.0 == EV_STOP), "the large one stops: {stop}");
}
