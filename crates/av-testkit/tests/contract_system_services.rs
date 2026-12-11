//! Contract tests of the system-service registry (`AddSystemService`, `GetSystemService`, `RemoveSystemService`) as the game reaches them, through the test facade only. The game context's lookup (`ctx().service`) is the one registry the crates read, so what is added and removed here is what they see.

use std::rc::Rc;

use av_testkit::api::*;
use av_testkit::{FakeDisasterInstance, FakeSimulator, World, original};

/// A service ID nobody else uses in these tests.
const SID_A: u32 = 0x5e41_0001;
const SID_B: u32 = 0x5e41_0002;
const SID_C: u32 = 0x5e41_0003;

fn svc(id: i32) -> Rc<dyn Object> {
    FakeDisasterInstance::with_id(id)
}

/// Behaviour: `GetSystemService` finds the service by its ID, then asks that service's the interface lookup for the IID. The interface it answers is returned; an interface it does not answer, and an unknown ID, give null.
/// Why: every service accessor (the ATM, the command server, the UI script service) goes through this lookup. A service answering the wrong interface would hand a caller a pointer of another type.
#[test]
fn get_system_service_finds_the_id_then_asks_query_interface() {
    let find = original!("cGZFramework::GetSystemService", "an ID the ff8 map lacks answers 0");
    let qi = original!("cGZFramework::GetSystemService", "the found service's InterfaceLookup(iid) decides");

    let w = World::builder().build();
    assert!(w.service::<dyn DisasterInstance>(SID_A).is_none(), "{find}");
    assert!(w.add_system_service(SID_A, 100, svc(7)));
    assert_eq!(w.service::<dyn DisasterInstance>(SID_A).map(|d| d.get_id()), Some(7), "{qi}");
    assert!(w.service::<dyn SimulatorInterface>(SID_A).is_none(), "{qi}");
    assert!(w.service::<dyn DisasterInstance>(SID_B).is_none(), "{find}");
}

/// Behaviour: `AddSystemService` refuses a service whose ID is already registered (returns false), and the first one keeps answering `GetSystemService`. A rejected add leaves the priority ordering untouched. Services enumerate by descending priority, with equal priorities the latest added listed first.
/// Why: two directors creating the same service (a second window manager) must not replace the one the game already holds. Init and enumeration order follow the priorities.
#[test]
fn add_system_service_refuses_a_taken_id_and_orders_by_priority() {
    let taken = original!("cGZFramework::AddSystemService", "an ID already in ff8: return 0");
    let order =
        original!("cGZFramework::MakeSystemServiceListCopy", "descending priority, equal priorities latest first");

    let w = World::builder().build();
    assert!(w.add_system_service(SID_A, 10, svc(1)));
    assert!(!w.add_system_service(SID_A, 99, svc(2)), "{taken}");
    assert_eq!(w.service::<dyn DisasterInstance>(SID_A).map(|d| d.get_id()), Some(1), "{taken}");
    assert!(w.add_system_service(SID_B, 20, svc(3)));
    assert!(w.add_system_service(SID_C, 10, svc(4)));
    let ours: Vec<u32> = w.system_services().into_iter().filter(|s| [SID_A, SID_B, SID_C].contains(s)).collect();
    assert_eq!(ours, [SID_B, SID_C, SID_A], "{order}");
}

/// Behaviour: after `RemoveSystemService`, `GetSystemService` for its ID answers null (also for a face the World registered under that ID), the other services stay, and the ID can be added again. `RemoveSystemService` returns true, even for a service it does not hold.
/// Removal also drops the service from the idle and tick lists and from the priority ordering.
/// Why: a service that shuts down mid-game (the animation tick manager, the 24-hour clock) must not be reachable afterwards, or callers would tick a dead object.
#[test]
fn remove_system_service_takes_the_id_out_of_the_lookup() {
    let erase = original!("cGZFramework::RemoveSystemService", "the ff8 node of the service is erased");

    let sim: Rc<dyn SimulatorInterface> = FakeSimulator::new().rc();
    let w = World::builder().service(SID_A, sim).build();
    assert!(w.add_system_service(SID_A, 10, svc(1)));
    assert!(w.add_system_service(SID_B, 10, svc(2)));
    assert!(w.service::<dyn SimulatorInterface>(SID_A).is_some(), "the World's face under the ID");
    assert!(w.remove_system_service(SID_A), "{erase}");
    assert!(w.service::<dyn DisasterInstance>(SID_A).is_none(), "{erase}");
    assert!(w.service::<dyn SimulatorInterface>(SID_A).is_none(), "{erase}");
    assert_eq!(w.service::<dyn DisasterInstance>(SID_B).map(|d| d.get_id()), Some(2), "{erase}");
    assert!(!w.system_services().contains(&SID_A), "{erase}");
    assert!(w.remove_system_service(SID_A), "{erase}");
    assert!(w.add_system_service(SID_A, 10, svc(5)), "{erase}");
    assert_eq!(w.service::<dyn DisasterInstance>(SID_A).map(|d| d.get_id()), Some(5), "{erase}");
}

/// Behaviour: a typed accessor of the game context answers the service registered under its ID, as the interface its callers use, and answers null once the service is removed. A service that also has an SL global is found through its registration whether or not the global has been stored.
/// Why: the game's classes name the service they want instead of passing numeric IDs; the accessor must see exactly what `GetSystemService` sees, from the registration to the removal. Boot code and the COM directors ask for a service before app init stores its global.
#[test]
fn typed_accessors_answer_what_is_registered_until_it_is_removed() {
    const SID_SIMULATOR: u32 = 0x4695_6659;
    const SID_ANIMATION_TICK_MANAGER: u32 = 0x86ad_10ec;
    let thin = |p: *const ()| p;

    let sim: Rc<dyn SimulatorInterface> = FakeSimulator::new().rc();
    let atm: Rc<dyn AnimationTickManagerInterface> = FakeAnimationTickManager::rc();
    let _w =
        World::builder().service(SID_SIMULATOR, sim.clone()).service(SID_ANIMATION_TICK_MANAGER, atm.clone()).build();
    let c = av_api::services::ctx();

    let found = c.try_simulator_service().expect("the registered simulator");
    assert_eq!(thin(Rc::as_ptr(&found).cast()), thin(Rc::as_ptr(&sim).cast()));
    assert!(c.try_simulator().is_none(), "the SL global is stored by city init, not by the registration");
    let found = c.try_animation_tick_manager().expect("the registered animation tick manager");
    assert_eq!(thin(Rc::as_ptr(&found).cast()), thin(Rc::as_ptr(&atm).cast()));
    assert!(c.try_game_data_registry().is_none(), "never registered");
    assert!(c.try_audio_scape_manager().is_none(), "never registered");
    assert!(c.try_ms2_service().is_none(), "never registered");

    assert!(c.remove_service(SID_ANIMATION_TICK_MANAGER));
    assert!(c.try_animation_tick_manager().is_none(), "removed");
    assert!(c.try_simulator_service().is_some(), "the other service stays");
}
