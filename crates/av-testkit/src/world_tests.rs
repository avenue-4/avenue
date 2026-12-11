//! The facade's own tests: each part reaches the mechanism it wraps.

use av_api::prelude::ctx;
use std::cell::RefCell;
use std::rc::Rc;

use av_api::{CityInterface, SimulatorInterface};
use framework::Object;
use framework::message2::{MessageRef, MessageTarget2Interface, TargetRef};

use crate::{FakeCity, FakeSimulator, Msg, World};

#[derive(Default)]
struct Listener {
    got: RefCell<Vec<(u32, u64)>>,
}

impl MessageTarget2Interface for Listener {
    fn do_message(&self, msg: &MessageRef) -> bool {
        self.got.borrow_mut().push((msg.get_type(), msg.get_data(1)));
        true
    }
}

#[test]
fn slots_are_set_for_the_world_and_cleared_after() {
    {
        let _w = World::builder().city(FakeCity::new().with_difficulty(2).rc()).build();
        assert_eq!(ctx().try_city().map(|c| c.get_difficulty_level()), Some(2));
    }
    assert!(ctx().try_city().is_none(), "dropping the World clears SL::spCity");
}

#[test]
fn service_answers_get_system_service() {
    let sim: Rc<dyn SimulatorInterface> = FakeSimulator::new().with_year(2003).rc();
    let _w = World::builder().service(0x4695_6659, sim).build();
    let got = av_api::sl::system_service::<dyn SimulatorInterface>(0x4695_6659).expect("registered");
    let mut y = 0;
    got.get_sim_date_fields(Some(&mut y), None, None, None, None);
    assert_eq!(y, 2003);
    assert!(av_api::sl::system_service::<dyn SimulatorInterface>(0x1234).is_none());
}

#[test]
fn create_queries_the_new_object_and_misses_by_iid() {
    fn make_city() -> Rc<dyn Object> {
        FakeCity::new().with_difficulty(1).rc()
    }
    let w = World::builder().classes(&[framework::class_registry::ComClass::new(0x8990_c372, make_city)]).build();
    // FakeCity answers CityInterface and Object only: create hands out the new object by the
    // face it answers and misses by an IID it does not.
    assert!(w.create::<dyn CityInterface>(0x8990_c372).is_some());
    assert!(w.create::<dyn SimulatorInterface>(0x8990_c372).is_none(), "an IID the class does not answer");
    assert!(w.create::<dyn CityInterface>(0x1).is_none(), "unknown CLSID");
}

#[test]
fn send_delivers_now_post_on_the_next_tick_and_both_are_recorded() {
    let mut w = World::builder().bus().build();
    let l = Rc::new(Listener::default());
    let t: TargetRef = l.clone();
    let ms2 = ctx().ms2();
    assert!(ms2.add_notification(&t, 0x1234));
    assert_eq!(w.subscriptions(&l), vec![0x1234]);

    w.send(0x1234, Msg::new().data(1, 7));
    assert_eq!(*l.got.borrow(), vec![(0x1234, 7)]);
    w.post(0x1234, Msg::new().data(1, 8));
    assert_eq!(l.got.borrow().len(), 1, "a post waits for the tick");
    w.tick(1);
    assert_eq!(*l.got.borrow(), vec![(0x1234, 7), (0x1234, 8)]);

    let sent = w.sent();
    assert_eq!(
        sent.iter().map(|s| (s.id, s.posted, s.data(1))).collect::<Vec<_>>(),
        vec![(0x1234, false, 7), (0x1234, true, 8)]
    );
    assert!(ms2.remove_notification(&t, 0x1234));
    assert!(w.subscriptions(&l).is_empty());
}

/// A class whose `interfaces!` list answers Object and SimulatorInterface, every
/// simulator method unreachable (the `FakeSimulatorInterface` defaults).
struct SimClass;
impl Object for SimClass {
    framework::interfaces! { SimClass { dyn Object, dyn SimulatorInterface } }
}
impl av_api::FakeSimulatorInterface for SimClass {}
fn make_sim_class() -> Rc<dyn Object> {
    Rc::new(SimClass)
}

/// Behaviour (facade): the World is one isolated game context, entered for its lifetime; the
/// context the thread had comes back when it drops (docs/ARCHITECTURE-TARGET.md 2.5).
#[test]
fn the_world_enters_its_own_context_and_gives_the_old_one_back() {
    let outer = av_api::services::ctx();
    {
        let _w = World::builder().city(FakeCity::new().rc()).build();
        let inner = av_api::services::ctx();
        assert!(!Rc::ptr_eq(&inner, &outer), "the World's own context is current");
        assert!(inner.try_city().is_some());
        assert!(outer.try_city().is_none(), "the thread's context is not written");
    }
    assert!(Rc::ptr_eq(&av_api::services::ctx(), &outer));
}

/// A class registered with the World is also what the global class-object lookup creates, for the game's own lookups as well as for `ctx().create`.
/// That lookup creates the object, then queries it for the requested IID.
#[test]
fn world_classes_are_what_gzcom_creates() {
    const CLSID: u32 = 0x1234_5678;
    let w = World::builder().classes(&[framework::class_registry::ComClass::new(CLSID, make_sim_class)]).build();
    let fw = av_base::Framework::current().expect("the World's framework");
    assert!(fw.com_ref().get_class_object(CLSID, av_api::IID_SIMULATOR).is_some(), "GZCOM sees the class");
    assert!(fw.com_ref().get_class_object(CLSID, 0xdead_beef).is_none(), "an IID the class does not answer");
    assert!(av_api::services::ctx().create::<dyn SimulatorInterface>(CLSID).is_some());
    assert!(w.create::<dyn SimulatorInterface>(CLSID).is_some());
    assert!(w.create::<dyn CityInterface>(CLSID).is_none());
}

/// Behaviour: `.service(sid, obj)` is a service of the World's context (`ctx().service`), so it
/// goes away with the World.
#[test]
fn a_world_service_lives_in_its_context() {
    let sim: Rc<dyn SimulatorInterface> = FakeSimulator::new().with_year(2001).rc();
    {
        let _w = World::builder().service(0x4695_6659, sim).build();
        assert!(av_api::services::ctx().service::<dyn SimulatorInterface>(0x4695_6659).is_some());
    }
    assert!(av_api::services::ctx().service::<dyn SimulatorInterface>(0x4695_6659).is_none());
    assert!(av_api::sl::system_service::<dyn SimulatorInterface>(0x4695_6659).is_none());
}

/// The World's `.dat` archives are resource managers. `GetResource(key, iid)` finds the record, creates the object with the factory for its type, then asks that object for the IID.
/// A type with no factory makes the lookup fail.
#[test]
fn resources_are_installed_as_sl_sp_rm() {
    const EXEMPLAR: u32 = 0x6534_284a;
    let dat = crate::Dat::File("SimCity_1.dat");
    if !dat.installed() {
        eprintln!("SimCity_1.dat missing: skipped");
        return;
    }
    let seen: Rc<RefCell<Vec<usize>>> = Rc::default();
    let s2 = seen.clone();
    let w = World::builder()
        .resources(dat)
        .resource_factory(EXEMPLAR, move |_key, bytes| {
            s2.borrow_mut().push(bytes.len());
            Some(make_sim_class())
        })
        .build();
    assert!(av_api::services::ctx().try_rm().is_some(), "SL::spRM is set");
    let (g, i) = w.resource_keys(EXEMPLAR)[0];
    let key = persist::ResourceKey { type_id: EXEMPLAR, group_id: g, instance_id: i };
    assert!(av_api::sl::get_resource::<dyn SimulatorInterface>(&key).is_some());
    assert_eq!(*seen.borrow(), vec![w.resource(EXEMPLAR, g, i).unwrap().len()], "the factory got the record");
    assert!(av_api::sl::get_resource::<dyn CityInterface>(&key).is_none(), "an IID the object does not answer");
    let (g2, i2) = w.resource_keys(0x8659_4000).first().copied().unwrap_or((0, 0));
    let other = persist::ResourceKey { type_id: 0x8659_4000, group_id: g2, instance_id: i2 };
    assert!(av_api::sl::get_resource::<dyn SimulatorInterface>(&other).is_none(), "no factory for the type");
}
