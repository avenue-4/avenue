//! Behaviour tests of AudioEventHandlerDisasterFire: the "Fires" layer of the audio scape,
//! which plays the crackle of burning buildings louder as more of them burn. Through the test
//! facade only (docs/CONTRACT-TESTS.md); the inventory is tests/BEHAVIOURS.md.

use av_api::msg::{self, MessageId};
use std::cell::RefCell;
use std::ffi::c_void;
use std::rc::{Rc, Weak};

use av_testkit::api::*;
use av_testkit::{Msg, original};

const CLSID_FIRE_HANDLER: u32 = 0x69e5_00bc;
const SERVICE_SCAPE_MANAGER: u32 = 0x49e5_0ba1;
const FIRE_LAYER: u32 = 0x49e4_ce85;

/// What the handler asked of the scape manager, in order.
#[derive(Debug, Clone, PartialEq)]
enum Call {
    CreateLayer(String, u32, u32, f32),
    RegisterSound(u32, u32, bool, i32, i32, i32),
    Insert(u32, [f32; 3], f32),
    Remove(u32),
}

#[derive(Default)]
struct Scape {
    calls: RefCell<Vec<Call>>,
}
impl Object for Scape {}
impl FakeAudioScapeManagerInterface for Scape {
    fn create_layer(&self, name: &EngineString, id: u32, kind: u32, radius: f32) -> bool {
        self.calls.borrow_mut().push(Call::CreateLayer(name.to_string(), id, kind, radius));
        true
    }
    fn register_layer_sound(&self, layer: u32, sound: u32, a: bool, b: i32, min: i32, max: i32) -> bool {
        self.calls.borrow_mut().push(Call::RegisterSound(layer, sound, a, b, min, max));
        true
    }
    fn insert_instance(&self, layer: u32, _id: u32, p: &Vector3, radius: f32) -> bool {
        self.calls.borrow_mut().push(Call::Insert(layer, [p.x, p.y, p.z], radius));
        true
    }
    fn remove_instance(&self, layer: u32, _id: u32) -> bool {
        self.calls.borrow_mut().push(Call::Remove(layer));
        true
    }
}

/// An occupant at a position; a burning one (FireOccupant) also answers 0x69d25c60.
struct Occupant {
    me: Weak<Occupant>,
    at: [f32; 3],
    fire: bool,
}
impl Occupant {
    fn new(at: [f32; 3], fire: bool) -> Rc<Occupant> {
        let made = Rc::new_cyclic(|me| Occupant { me: me.clone(), at, fire });
        let occ: Rc<dyn OccupantInterface> = made.clone();
        framework::concrete_slot::publish_role(&occ);
        made
    }
}
impl Object for Occupant {
    framework::interfaces! { Occupant {
        dyn OccupantInterface,
        dyn FireOccupantInterface => |o| if o.fire { o.me.upgrade().map(|m| m as Rc<dyn FireOccupantInterface>) } else { None },
        dyn Object,
    } }
}
impl FakeOccupantInterface for Occupant {
    fn as_fire_occupant(&self) -> Option<Rc<dyn FireOccupantInterface>> {
        if self.fire { self.me.upgrade().map(|m| m as Rc<dyn FireOccupantInterface>) } else { None }
    }
    fn get_position(&self, p: &mut [f32; 3]) {
        *p = self.at;
    }
}
impl FakeFireOccupantInterface for Occupant {}

/// An occupant manager whose IterateOccupants(filter) calls back every occupant the filter
/// includes, and records whether a filter came.
#[derive(Default)]
struct Occupants {
    all: RefCell<Vec<Rc<dyn OccupantInterface>>>,
    filtered: RefCell<Vec<bool>>,
}
impl Object for Occupants {}
impl FakeOccupantManagerInterface for Occupants {
    fn iterate_occupants_filter(
        &self,
        f: fn(&Rc<dyn OccupantInterface>, *mut c_void) -> bool,
        callback_data: *mut c_void,
        _min: Option<&[i32; 2]>,
        _max: Option<&[i32; 2]>,
        filter: Option<&Rc<dyn OccupantFilterInterface>>,
    ) -> bool {
        self.filtered.borrow_mut().push(filter.is_some());
        for o in self.all.borrow().iter() {
            if filter.is_none_or(|flt| flt.is_occupant_included(Some(o))) {
                f(o, callback_data);
            }
        }
        true
    }
}

fn started(scape: &Rc<Scape>, occupants: Option<Rc<Occupants>>) -> (World, Rc<dyn InitShutdown>) {
    let mut b = World::builder()
        .classes(av_audio::CLASSES)
        .bus()
        .service::<dyn AudioScapeManagerInterface>(SERVICE_SCAPE_MANAGER, scape.clone());
    if let Some(o) = occupants {
        b = b.occupant_manager(o);
    }
    let w = b.build();
    let h = w
        .create::<dyn InitShutdown>(CLSID_FIRE_HANDLER)
        .expect("cSC4AudioEventHandlerDisasterFire as cIGZInitShutdown");
    assert!(h.init(), "Init");
    (w, h)
}

/// Init subscribes the handler to the occupant inserted and removed messages and to the city's post-init, takes the scape manager service, creates the layer "Fires" (radius 100) and registers its three crackle sounds by fire count: 0x29dc19ef for 1..9 fires, 0x09dc19a2 for 10..49 and 0x09dc1982 for 50 and more.
/// Why: a city on fire sounds louder the more buildings burn; without Init the fires are silent.
#[test]
fn init_creates_the_fires_layer_with_three_sounds() {
    let subscribe =
        original!("cSC4AudioEventHandlerDisasterFire::Init", "AddNotification 0x99ef1142, 0x99ef1143, 0x26d31ec1");
    let layer = original!(
        "cSC4AudioEventHandlerDisasterFire::Init",
        "CreateLayer(\"Fires\", 0x49e4ce85, 0, 100.0) and three RegisterLayerSound"
    );
    let scape = Rc::new(Scape::default());
    let (w, h) = started(&scape, None);
    let mut subscribed = w.subscriptions(&h);
    subscribed.sort_unstable();
    assert_eq!(
        subscribed,
        vec![
            <msg::CityPostInit as MessageId>::ID,
            <msg::OccupantInserted as MessageId>::ID,
            <msg::OccupantRemoved as MessageId>::ID
        ],
        "{subscribe}"
    );
    assert_eq!(
        *scape.calls.borrow(),
        vec![
            Call::CreateLayer("Fires".into(), FIRE_LAYER, 0, 100.0),
            Call::RegisterSound(FIRE_LAYER, 0x29dc_19ef, true, 0, 1, 9),
            Call::RegisterSound(FIRE_LAYER, 0x09dc_19a2, true, 0, 10, 49),
            Call::RegisterSound(FIRE_LAYER, 0x09dc_1982, true, 0, 50, i32::MAX),
        ],
        "{layer}"
    );
    assert!(h.init(), "a second Init answers true and does nothing: {layer}");
    assert_eq!(scape.calls.borrow().len(), 4, "{layer}");
}

/// A burning occupant (one that answers the fire-occupant interface query) inserted into the city enters the "Fires" layer at its position with radius 0; removed, it leaves the layer. Other occupants are ignored.
/// Why: each fire the disaster starts is one more voice in the crackle; a put-out fire must leave the count, or the city keeps crackling.
#[test]
fn burning_occupants_enter_and_leave_the_fires_layer() {
    let msg = original!(
        "cSC4AudioEventHandlerDisasterFire::DoMessage",
        "0x99ef1142 inserts, 0x99ef1143 removes a fire occupant in layer 0x49e4ce85"
    );
    let included = original!(
        "cSC4AudioEventHandlerDisasterFire::IsOccupantIncluded",
        "only occupants that answer InterfaceLookup(0x69d25c60)"
    );
    let scape = Rc::new(Scape::default());
    let (w, _h) = started(&scape, None);
    scape.calls.borrow_mut().clear();
    let fire = Occupant::new([10.0, 2.0, 30.0], true);
    let house = Occupant::new([50.0, 0.0, 50.0], false);
    w.send(<msg::OccupantInserted as MessageId>::ID, Msg::new().unknown(house.clone()));
    assert!(scape.calls.borrow().is_empty(), "{included}");
    w.send(<msg::OccupantInserted as MessageId>::ID, Msg::new().unknown(fire.clone()));
    w.send(<msg::OccupantRemoved as MessageId>::ID, Msg::new().unknown(fire.clone()));
    w.send(<msg::OccupantRemoved as MessageId>::ID, Msg::new().unknown(house));
    assert_eq!(
        *scape.calls.borrow(),
        vec![Call::Insert(FIRE_LAYER, [10.0, 2.0, 30.0], 0.0), Call::Remove(FIRE_LAYER)],
        "{msg}"
    );
}

/// When a city is loaded the handler walks the occupant manager with itself as the filter, so every fire already burning in the saved city enters the layer.
/// Why: a city saved during a fire must crackle again when it is loaded.
#[test]
fn city_load_inserts_the_fires_already_burning() {
    let walk = original!(
        "cSC4AudioEventHandlerDisasterFire::DoMessage",
        "0x26d31ec1: IterateOccupants with the handler as the filter"
    );
    let callback = original!(
        "cSC4AudioEventHandlerDisasterFire::IterateFireOccupantCallback",
        "InsertInstance(0x49e4ce85, occupant, position, 0)"
    );
    let scape = Rc::new(Scape::default());
    let occupants = Rc::new(Occupants::default());
    occupants.all.borrow_mut().push(Occupant::new([1.0, 0.0, 2.0], true));
    occupants.all.borrow_mut().push(Occupant::new([3.0, 0.0, 4.0], false));
    occupants.all.borrow_mut().push(Occupant::new([5.0, 0.0, 6.0], true));
    let (w, _h) = started(&scape, Some(occupants.clone()));
    scape.calls.borrow_mut().clear();
    w.send(<msg::CityPostInit as MessageId>::ID, Msg::new());
    assert_eq!(*occupants.filtered.borrow(), vec![true], "{walk}");
    assert_eq!(
        *scape.calls.borrow(),
        vec![Call::Insert(FIRE_LAYER, [1.0, 0.0, 2.0], 0.0), Call::Insert(FIRE_LAYER, [5.0, 0.0, 6.0], 0.0)],
        "{callback}"
    );
}

/// Shutdown unsubscribes the three messages and lets the scape manager go, if the handler was initialized; a fire inserted after it is not heard.
/// Why: the audio director shuts the handler down when the game exits; messages after that would reach a released scape manager.
#[test]
fn shutdown_unsubscribes() {
    let shutdown = original!(
        "cSC4AudioEventHandlerDisasterFire::Shutdown",
        "RemoveNotification of the three messages, Release of the scape manager"
    );
    let scape = Rc::new(Scape::default());
    let (w, h) = started(&scape, None);
    assert!(h.shutdown(), "{shutdown}");
    assert!(w.subscriptions(&h).is_empty(), "{shutdown}");
    scape.calls.borrow_mut().clear();
    w.send(<msg::OccupantInserted as MessageId>::ID, Msg::new().unknown(Occupant::new([0.0; 3], true)));
    assert!(scape.calls.borrow().is_empty(), "{shutdown}");
}

/// The fire handler subscribes to the raw occupant-inserted id 0x99ef1142; without this subscription a new fire never enters the "Fires" layer.
/// Messages are matched by raw id, so without this subscription a new fire never enters the "Fires" layer.
#[test]
fn init_subscribes_the_raw_occupant_inserted_id() {
    let scape = Rc::new(Scape::default());
    let (w, h) = started(&scape, None);
    assert!(w.subscriptions(&h).contains(&0x99ef_1142));
}
