//! Contract tests of the simple ordinances, through the test facade only (docs/CONTRACT-TESTS.md).

use av_testkit::api::*;
use av_testkit::original;

/// OrdinanceYouthCurfew's CLSID (`COM_CreateOrdinanceYouthCurfew`, COMDirector table).
const CLSID_YOUTH_CURFEW: u32 = 0xc2bf_1dc5;

fn ordinance(w: &World) -> std::rc::Rc<dyn Ordinance> {
    w.create::<dyn Ordinance>(CLSID_YOUTH_CURFEW).expect("cSC4OrdinanceYouthCurfew answers cISC4Ordinance")
}

/// `CheckConditions` is false while the ordinance is disabled and false without a simulator.
/// Otherwise it compares the simulator's year with the first available year as unsigned numbers, so a negative year passes.
/// It asks `GetSimDate` for the year only.
/// A disabled ordinance, or a city with no simulator yet, must never be offered, whatever its year.
#[test]
fn check_conditions_needs_enabled_and_a_simulator_and_compares_the_year_unsigned() {
    let enabled = original!(
        "cSC4OrdinanceSimple::CheckConditions",
        "a disabled ordinance (+0xdb == 0) fails CheckConditions before the simulator is read"
    );
    let no_sim =
        original!("cSC4OrdinanceSimple::CheckConditions", "with SL::spSimulator null CheckConditions answers false");
    let unsigned = original!(
        "cSC4OrdinanceSimple::CheckConditions",
        "the year compare is unsigned (setae): year -1 is >= any first available year"
    );
    let year_only =
        original!("cSC4OrdinanceSimple::CheckConditions", "GetSimDate (+0x38) gets the year pointer and four nulls");

    // No simulator.
    {
        let w = World::builder().classes(av_sim::CLASSES).build();
        let o = ordinance(&w);
        assert!(o.set_enabled(true));
        assert!(!o.check_conditions(), "{no_sim}");
    }

    // A simulator in year -1 (0xffffffff unsigned).
    let sim = FakeSimulator::new().with_year(-1).rc();
    let w = World::builder().classes(av_sim::CLASSES).simulator(sim.clone()).build();
    let o = ordinance(&w);

    assert!(o.set_enabled(false));
    assert!(!o.check_conditions(), "{enabled}");
    assert_eq!(sim.last_date_outs.get(), None, "{enabled}");

    assert!(o.set_enabled(true));
    assert!(o.check_conditions(), "{unsigned}");
    assert_eq!(sim.last_date_outs.get(), Some([true, false, false, false, false]), "{year_only}");
}
