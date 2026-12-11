//! Contract tests of the simulator as a system service, through the test facade only (docs/CONTRACT-TESTS.md): what Init registers with the framework is what `GetSystemService` returns, so the game-pause call reaches it, and a holder's late `HiddenResume` after the city shut it down stays a count change.

use av_iface::msg::{self, MessageId};
use std::rc::Rc;

use av_testkit::api::*;
use av_testkit::{World, original};

const CLSID_SIMULATOR: u32 = 0x2990_c1e5;
/// The simulator's system service ID, used together with its interface ID to look the simulator up.
const SID_SIMULATOR: u32 = 0x4695_6659;

fn same(a: &Rc<dyn SimulatorInterface>, b: &Rc<dyn SimulatorInterface>) -> bool {
    std::ptr::addr_eq(Rc::as_ptr(a), Rc::as_ptr(b))
}

/// Behaviour: Init adds the simulator to the framework's system services, so GetSystemService(0x46956659, IID SimulatorInterface) answers it until Shutdown removes it.
/// Init fetches the framework handle and registers the simulator through its vtable; Shutdown removes it again through the same vtable.
/// Why: the game-pause call reaches the simulator only through that lookup. A simulator the lookup misses is never paused by a dialog, a save or a partial city close.
#[test]
fn init_makes_the_simulator_a_system_service_until_shutdown() {
    let add = original!("cSC4Simulator::Init", "AddSystemService(this+0x10): the lookup finds the simulator");
    let remove = original!("cSC4Simulator::Shutdown", "RemoveSystemService(this+0x10): the lookup misses it");

    let w = World::builder().classes(av_ui::CLASSES).bus().build();
    let sim = w.create::<dyn SimulatorInterface>(CLSID_SIMULATOR).expect("cSC4Simulator by CLSID");
    assert!(w.service::<dyn SimulatorInterface>(SID_SIMULATOR).is_none(), "{add}");
    assert!(sim.init());
    let found = w.service::<dyn SimulatorInterface>(SID_SIMULATOR).expect("GetSystemService after Init");
    assert!(same(&found, &sim), "{add}");
    assert!(w.system_services().contains(&SID_SIMULATOR), "{add}");
    drop(found);
    assert!(sim.shutdown());
    assert!(w.service::<dyn SimulatorInterface>(SID_SIMULATOR).is_none(), "{remove}");
    assert!(!w.system_services().contains(&SID_SIMULATOR), "{remove}");
}

/// Behaviour: the order of a city close. A holder of the simulator (the model background loader) has it hidden-paused. The partial close's pause hidden-pauses it once more through the service lookup and never resumes it. The city's Shutdown clears the spMS2 field, then the view's teardown makes the holder's `HiddenResume`. `HiddenResume` posts only when the count reaches 0, and posting reads spMS2 without a null check. The count stays above 0, so nothing is posted and the null field is never read.
/// Why: posting with that field null panicked on every city close made while the loader had the simulation suspended (the save/reload round trip of Berlin/Tegel, the input:ui exits).
#[test]
fn a_hidden_resume_after_the_city_closed_posts_nothing() {
    let lookup = original!("SC4GamePause", "GetSystemService(0x46956659, 0x8695664e) finds the simulator");
    let pause = original!("SC4GamePause", "HiddenPause (+0x50) of the simulator the lookup found");
    let resume = original!("cSC4Simulator::HiddenResume", "decl 0x4c; je: posts only when the count reaches 0");

    let w = World::builder().classes(av_ui::CLASSES).bus().build();
    let sim = w.create::<dyn SimulatorInterface>(CLSID_SIMULATOR).expect("cSC4Simulator by CLSID");
    assert!(sim.init());
    // The city's post-init resume of the hidden pause that Init sets,
    // then the loader's hidden pause from the background-to-main thread communications.
    sim.hidden_resume();
    assert!(!sim.is_hidden_paused());
    sim.hidden_pause();
    assert!(sim.is_hidden_paused());
    // PartialCloseCity: GamePause(1, 0, 1, 1, 1) through the lookup.
    let through_lookup = w.service::<dyn SimulatorInterface>(SID_SIMULATOR).unwrap_or_else(|| panic!("{lookup}"));
    w.clear_sent();
    through_lookup.hidden_pause();
    drop(through_lookup);
    assert!(
        w.sent().iter().all(|s| s.id != <msg::HiddenPause as MessageId>::ID),
        "{pause}: the count went 1 -> 2, nothing posted"
    );
    // The city's Shutdown, then the loader's HiddenResume from the view's teardown.
    assert!(sim.shutdown());
    w.clear_sent();
    sim.hidden_resume();
    assert!(sim.is_hidden_paused(), "{resume}: 2 -> 1, still hidden-paused");
    assert!(w.sent().iter().all(|s| s.id != <msg::HiddenPause as MessageId>::ID), "{resume}");
}
