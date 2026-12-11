//! Contract tests of the disaster classes' messages (subscriptions, `DoMessage`, senders), through
//! the test facade only (docs/CONTRACT-TESTS.md).

use av_api::msg::{self, MessageId};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use av_testkit::api::*;
use av_testkit::original;
use framework::cast::*;

const CLSID_DISASTER_MANAGER_EFFECT: u32 = 0x6a7b_3e9b;
/// Message id under which the effect manager is looked up through `GetDisasterManager`.
const ID_DISASTER_MANAGER_EFFECT: u32 = 0x6a7b_4397;

/// A disaster layer that hands out one manager and records what the instances tell it.
struct Layer {
    manager: RefCell<Option<Rc<dyn DisasterManagerInterface>>>,
    begun: Cell<u32>,
    ended: Cell<u32>,
    registered: RefCell<Vec<(i32, i32)>>,
    unregistered: Cell<u32>,
}
impl Object for Layer {}
impl FakeDisasterLayerInterface for Layer {
    fn get_disaster_manager(&self, id: u32) -> Option<Rc<dyn DisasterManagerInterface>> {
        self.manager.borrow().clone().filter(|_| id == ID_DISASTER_MANAGER_EFFECT)
    }
    fn disaster_has_begun(&self, _i: Option<&Rc<dyn DisasterInstance>>) {
        self.begun.set(self.begun.get() + 1);
    }
    fn disaster_has_ended(&self) {
        self.ended.set(self.ended.get() + 1);
    }
    fn register_disaster_location(
        &self,
        _i: Option<&Rc<dyn DisasterInstance>>,
        x: i32,
        z: i32,
        _o: Option<&Rc<dyn OccupantInterface>>,
        _zoom: i32,
        _go: bool,
    ) -> bool {
        self.registered.borrow_mut().push((x, z));
        true
    }
    fn unregister_disaster_locations(&self, _i: Option<&Rc<dyn DisasterInstance>>) -> bool {
        self.unregistered.set(self.unregistered.get() + 1);
        true
    }
}

/// A city with a disaster layer and 16 m cells.
struct City(Rc<dyn DisasterLayerInterface>);
impl Object for City {}
impl FakeCityInterface for City {
    fn get_disaster_layer(&self) -> Option<Rc<dyn DisasterLayerInterface>> {
        Some(self.0.clone())
    }
    fn position_to_cell(&self, x: f32, z: f32, cx: &mut i32, cz: &mut i32) {
        *cx = (x / 16.0).trunc_sat::<i32>();
        *cz = (z / 16.0).trunc_sat::<i32>();
    }
}

/// A visual effect that records its finish message and whether it runs.
#[derive(Default)]
struct Effect {
    finish: Cell<(u32, u32)>,
    started: Cell<bool>,
    floats: RefCell<Vec<(u32, Vec<f32>)>>,
}
impl Object for Effect {}
impl FakeVisualEffectInterface for Effect {
    fn set_finish_notify_message(&self, msg: u32, context: u32) {
        self.finish.set((msg, context));
    }
    fn set_void_params(&self, _p: VisualEffectParamType, _a: &[*mut std::ffi::c_void]) -> bool {
        true
    }
    fn start(&self, _t: VisualEffectTransitionType) {
        self.started.set(true);
    }
    fn is_started(&self) -> bool {
        self.started.get()
    }
    fn stop(&self, _t: VisualEffectTransitionType) {
        self.started.set(false);
    }
    fn set_float_params(&self, p: VisualEffectParamType, a: &[f32]) -> bool {
        self.floats.borrow_mut().push((p.0, a.to_vec()));
        true
    }
}

/// A World with the effect manager behind a recording layer.
fn effect_world() -> (World, Rc<Layer>, Rc<dyn DisasterManagerEffectInterface>) {
    let layer = Rc::new(Layer {
        manager: RefCell::default(),
        begun: Cell::new(0),
        ended: Cell::new(0),
        registered: RefCell::default(),
        unregistered: Cell::new(0),
    });
    let w = World::builder().classes(av_disasters::CLASSES).city(Rc::new(City(layer.clone()))).bus().build();
    let manager = w.create::<dyn DisasterManagerInterface>(CLSID_DISASTER_MANAGER_EFFECT).expect("effect manager");
    *layer.manager.borrow_mut() = Some(manager.clone());
    let m = w.role::<dyn DisasterManagerEffectInterface, _>(&manager).expect("cISC4DisasterManagerEffect");
    (w, layer, m)
}

/// The address the original compares GetData1/GetVoid1 with (`cmpq %r14, %rax`: the object).
fn address<T: ?Sized>(r: &Rc<T>) -> u64 {
    Rc::as_ptr(r).cast::<()>() as u64
}

/// Behaviour: a started disaster effect subscribes to 0x2a7b582d and 0x2a7b582e; a 0x2a7b582e whose `GetVoid1` is the instance moves it to (`GetData2`, `GetData3`); one for another object does nothing; a 0x2a7b582d whose `GetData1` is the instance shuts it down (both notifications removed, `DisasterHasEnded` and `UnregisterDisasterLocations` on the layer).
/// Why: the visual effect reports its end and its moving cell this way; a receiver that misread the slot would leave a finished effect registered as an ongoing disaster (the game stays paused).
#[test]
fn disaster_effect_follows_its_location_and_ends_on_its_finish_message() {
    let do_msg = original!(
        "cSC4DisasterInstanceEffect::DoMessage",
        "0x2a7b582e for this: cell = (GetData2, GetData3); 0x2a7b582d for this: Shutdown"
    );
    let subs = original!("cSC4DisasterInstanceEffect::Init", "AddNotification of 0x2a7b582d and 0x2a7b582e");
    let unsubs = original!(
        "cSC4DisasterInstanceEffect::Shutdown",
        "RemoveNotification of both, DisasterHasEnded, UnregisterDisasterLocations"
    );
    let layer = Rc::new(Layer {
        manager: RefCell::default(),
        begun: Cell::new(0),
        ended: Cell::new(0),
        registered: RefCell::default(),
        unregistered: Cell::new(0),
    });
    let w = World::builder().classes(av_disasters::CLASSES).city(Rc::new(City(layer.clone()))).bus().build();
    let manager = w.create::<dyn DisasterManagerInterface>(CLSID_DISASTER_MANAGER_EFFECT).expect("effect manager");
    *layer.manager.borrow_mut() = Some(manager.clone());
    let m = w.role::<dyn DisasterManagerEffectInterface, _>(&manager).expect("cISC4DisasterManagerEffect");
    let fx = Rc::new(Effect::default());
    let fxi: Rc<dyn VisualEffectInterface> = fx.clone();
    let inst = m.start_disaster_effect(Some(&fxi), &Vector3 { x: 32.0, y: 0.0, z: 48.0 }, 9).expect("instance");
    assert_eq!(
        w.subscriptions(&inst),
        vec![<msg::DisasterEffectFinished as MessageId>::ID, <msg::DisasterEffectLocation as MessageId>::ID],
        "{subs}"
    );
    assert_eq!(layer.begun.get(), 1, "{subs}");
    assert_eq!(fx.finish.get().0, <msg::DisasterEffectFinished as MessageId>::ID, "{subs}");
    let (mut x, mut z) = (0, 0);
    assert!(inst.get_location(&mut x, &mut z));
    assert_eq!((x, z), (2, 3));

    let me = address(&inst);
    w.send(<msg::DisasterEffectLocation as MessageId>::ID, Msg::new().data(1, me ^ 0x10).data(2, 7).data(3, 8));
    inst.get_location(&mut x, &mut z);
    assert_eq!((x, z), (2, 3), "{do_msg}: another object's location");
    w.send(
        <msg::DisasterEffectLocation as MessageId>::ID,
        Msg::new().data(1, me).data(2, 7).data(3, (-5i64).cast_unsigned()),
    );
    inst.get_location(&mut x, &mut z);
    assert_eq!((x, z), (7, -5), "{do_msg}");

    w.send(<msg::DisasterEffectFinished as MessageId>::ID, Msg::new().data(1, me ^ 0x10));
    assert_eq!(layer.ended.get(), 0, "{do_msg}: another object's finish");
    w.send(<msg::DisasterEffectFinished as MessageId>::ID, Msg::new().data(1, me));
    assert_eq!(layer.ended.get(), 1, "{do_msg}");
    assert_eq!(layer.unregistered.get(), 1, "{unsubs}");
    assert!(w.subscriptions(&inst).is_empty(), "{unsubs}");
    assert!(!fx.started.get(), "{unsubs}");
}

/// Behaviour (intentional divergence, 64-bit pointer truncation): the finish message ends the disaster, as in the 32-bit build. Init hands the effect `this` cut to 32 bits; the effect posts that value zero-extended as data 1. A 64-bit build compares it with its full 64-bit `this`. Heap objects there sit above 4 GB, so the compare never matches and the meteor, robot, UFO and tornado stay ongoing with the clock emergency-paused.
/// This code compares the low 32 bits: the truncated tag ends the instance once (`DisasterHasEnded`, so the layer's `EmergencyResume`). A later `Stop` or repeated finish does nothing more, and a tag whose low 32 bits differ is still ignored. `Stop` alone ends an instance the same way.
/// Why: without this, every effect disaster freezes the game clock until the city is left (`IsADisasterOngoing` stays 1 after the click).
#[test]
fn disaster_effect_is_ended_once_by_its_truncated_finish_message_or_by_stop() {
    let init =
        original!("cSC4DisasterInstanceEffect::Init", "SetFinishNotifyMessage(0x2a7b582d, (int)this): movl %ebx, %edx");
    let do_msg = original!(
        "cSC4DisasterInstanceEffect::DoMessage",
        "GetData1 vs this: the port compares the low 32 bits (Aspyr's cmpq never matched above 4 GB)"
    );
    let stop = original!("cSC4DisasterInstanceEffect::Stop", "Shutdown: DisasterHasEnded");
    let (w, layer, m) = effect_world();
    let count = || layer.manager.borrow().as_ref().expect("manager").get_active_instance_count();

    // The truncated finish message ends it, exactly once.
    let fx = Rc::new(Effect::default());
    let fxi: Rc<dyn VisualEffectInterface> = fx.clone();
    let inst = m.start_disaster_effect(Some(&fxi), &Vector3 { x: 32.0, y: 0.0, z: 48.0 }, 9).expect("instance");
    assert_eq!(layer.begun.get(), 1, "{init}");
    let me = address(&inst);
    assert!(me > u64::from(u32::MAX), "the test needs a heap address above 4 GB, as in the 64-bit binary: {me:#x}");
    let (ty, data) = fx.finish.get();
    assert_eq!(ty, <msg::DisasterEffectFinished as MessageId>::ID, "{init}");
    assert_eq!(data, me.trunc::<u32>(), "{init}");

    // Another object's tag: same high half, different low 32 bits.
    w.send(ty, Msg::new().data(1, u64::from(data ^ 0x10)));
    assert_eq!(layer.ended.get(), 0, "{do_msg}: another object's finish");
    assert_eq!(count(), 1, "{do_msg}: the instance stays in the manager's list");
    assert_eq!(w.subscriptions(&inst).len(), 2, "{do_msg}: still subscribed");

    // What the visual effect posts when the meteor's effect finishes.
    w.send(ty, Msg::new().data(1, u64::from(data)));
    assert_eq!(layer.ended.get(), 1, "{do_msg}: the truncated tag ends it");
    assert_eq!(layer.unregistered.get(), 1, "{do_msg}");
    assert_eq!(count(), 0, "{do_msg}");
    assert!(w.subscriptions(&inst).is_empty(), "{do_msg}");
    assert!(!fx.started.get(), "{do_msg}");
    // Already shut down: neither a later Stop nor a repeated finish ends it again.
    assert!(inst.stop(), "{stop}");
    w.send(ty, Msg::new().data(1, u64::from(data)));
    assert_eq!(layer.ended.get(), 1, "{do_msg}: ended exactly once");

    // Stop ends another instance, exactly once.
    let fx2 = Rc::new(Effect::default());
    let fxi2: Rc<dyn VisualEffectInterface> = fx2.clone();
    let inst2 = m.start_disaster_effect(Some(&fxi2), &Vector3 { x: 32.0, y: 0.0, z: 48.0 }, 10).expect("instance");
    assert_eq!(count(), 1, "{init}");
    assert!(inst2.stop(), "{stop}");
    assert_eq!(layer.ended.get(), 2, "{stop}");
    assert_eq!(layer.unregistered.get(), 2, "{stop}");
    assert_eq!(count(), 0, "{stop}");
    assert!(w.subscriptions(&inst2).is_empty(), "{stop}");
    // A second Stop or a late finish message finds it shut down already.
    assert!(inst2.stop(), "{stop}");
    w.send(ty, Msg::new().data(1, u64::from(fx2.finish.get().1)));
    assert_eq!(layer.ended.get(), 2, "{stop}: ended exactly once");
}

/// Behaviour: the effect manager's `AttractDisasterEffect` moves the first instance of its list to the point (`SetLocation`: the cell and a new `RegisterDisasterLocation`), `CancelAttract` zeroes its effect's float parameter 11; with no active instance both do nothing.
/// Why: the meteor and UFO tools steer their running effect this way; a lost cast would leave the effect where it started.
#[test]
fn effect_manager_steers_its_first_instance() {
    let attract = original!(
        "cSC4DisasterManagerEffect::AttractDisasterEffect",
        "the first list entry's object (ptr - 0x10) gets its own SetLocation"
    );
    let cancel = original!("cSC4DisasterManagerEffect::CancelAttract", "the first instance's CancelAttract");
    let (_w, layer, m) = effect_world();
    m.attract_disaster_effect(&[64.0, 0.0, 80.0]);
    m.cancel_attract();
    assert!(layer.registered.borrow().is_empty(), "{attract}: no instance, nothing");
    let fx = Rc::new(Effect::default());
    let fxi: Rc<dyn VisualEffectInterface> = fx.clone();
    let inst = m.start_disaster_effect(Some(&fxi), &Vector3 { x: 0.0, y: 0.0, z: 0.0 }, 1).expect("instance");
    m.attract_disaster_effect(&[64.0, 0.0, 80.0]);
    let (mut x, mut z) = (0, 0);
    inst.get_location(&mut x, &mut z);
    assert_eq!((x, z), (4, 5), "{attract}");
    assert_eq!(layer.registered.borrow().last(), Some(&(4, 5)), "{attract}");
    m.cancel_attract();
    assert_eq!(fx.floats.borrow().last(), Some(&(11, vec![0.0])), "{cancel}");
}

/// Behaviour: the last Release of a started disaster instance shuts it down: its notifications go, the layer hears `DisasterHasEnded` and `UnregisterDisasterLocations`, and the manager drops it from its list. A Release that is not the last does nothing; the manager's list holds one count.
/// Why: a disaster whose last owner lets go while it runs (the manager's Shutdown, a tool that drops it) would keep its subscriptions and its tick target, and the layer would never hear that the disaster ended (the game stays paused in damage assessment).
#[test]
fn the_last_release_of_a_started_instance_shuts_it_down() {
    let dtor = original!(
        "cSC4DisasterInstanceEffect::~cSC4DisasterInstanceEffect",
        "`cmpb $0, 0x28(%rbx)`: when started, Shutdown runs before the base destructor"
    );
    let list = original!(
        "cSC4DisasterManager::AddInstanceToList",
        "a newly listed instance is AddRef'd (the list owns one count)"
    );
    let (w, layer, m) = effect_world();
    let fx = Rc::new(Effect::default());
    let fxi: Rc<dyn VisualEffectInterface> = fx.clone();
    let inst = m.start_disaster_effect(Some(&fxi), &Vector3 { x: 32.0, y: 0.0, z: 48.0 }, 9).expect("instance");
    let mgr = w.role::<dyn DisasterManagerInterface, _>(&m).expect("manager");
    assert_eq!(mgr.get_instances().len(), 1, "{list}");

    framework::refcount::add_ref(&*inst);
    framework::refcount::release(&*inst);
    assert_eq!(mgr.get_instances().len(), 1, "{dtor}: a Release that is not the last");
    assert_eq!(layer.ended.get(), 0, "{dtor}: a Release that is not the last");

    framework::refcount::release(&*inst);
    assert_eq!(layer.ended.get(), 1, "{dtor}");
    assert_eq!(layer.unregistered.get(), 1, "{dtor}");
    assert!(mgr.get_instances().is_empty(), "{dtor}");
    assert!(w.subscriptions(&inst).is_empty(), "{dtor}");
    assert!(!fx.started.get(), "{dtor}");
}
