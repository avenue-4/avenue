//! The CLSIDs of this crate's classes and their creation functions, registered with the COM director the same way the application's COM tables register them (see `classes.rs` and `classes_adv.rs`). Used by the test facade (`World::builder().classes(av_advisors::CLASSES)`, docs/CONTRACT-TESTS.md); the game does not read this list.

use std::rc::Rc;

use framework::Object;
use framework::class_registry::ComClass;

/// (CLSID, `COM_Create<Class>`), in avenue's table order.
pub const CLASSES: &[ComClass] = &[
    // Main advisor class, created as `AdvisorObject`.
    ComClass::new(0xeac937b4, || -> Rc<dyn Object> { crate::advisor::AdvisorObject::new() }),
    // Safety advisor class.
    ComClass::new(0xea19e825, || -> Rc<dyn Object> { crate::advisor_safety::AdvisorSafety::new() }),
    // Traffic advisor class.
    ComClass::new(0x4a3ad3e1, || -> Rc<dyn Object> { crate::advisor_traffic::AdvisorTraffic::new() }),
    // Finance advisor class.
    ComClass::new(0xaa5292d7, || -> Rc<dyn Object> { crate::advisor_finance::AdvisorFinance::new() }),
    // HQ advisor class.
    ComClass::new(0x6a5f8755, || -> Rc<dyn Object> { crate::advisor_hq::AdvisorHQ::new() }),
    // Base advisor class, created as `AdvisorBaseObject`.
    ComClass::new(0xca09f543, || -> Rc<dyn Object> { crate::advisor::AdvisorBaseObject::new() }),
    // City situations advisor class.
    ComClass::new(0x4be372cd, || -> Rc<dyn Object> { crate::advisor_city_situations::AdvisorCitySituations::new() }),
    // MySim class.
    ComClass::new(0x4a1dbbbf, || -> Rc<dyn Object> { crate::my_sim::MySim::gzcom_create() }),
    // MySim dispatch class.
    ComClass::new(0xcbc14674, || -> Rc<dyn Object> { crate::my_sim_dispatch::MySimDispatch::gzcom_create() }),
    // MyStreet simulation class.
    ComClass::new(0x0bf606a5, || -> Rc<dyn Object> { crate::my_street_sim::MyStreetSim::gzcom_create() }),
    // MySimAgentSimulator
    ComClass::new(0x29e37dec, || -> Rc<dyn Object> { crate::my_sim_agent_simulator::MySimAgentSimulator::new() }),
    // Advice
    ComClass::new(0x8a09f5f4, || -> Rc<dyn Object> { crate::advice::Advice::new() }),
    // AdvisorSystem
    ComClass::new(0x4a0dd616, || -> Rc<dyn Object> { crate::advisor_system::AdvisorSystem::new() }),
    // AdviceSubject
    ComClass::new(0x6a26d049, || -> Rc<dyn Object> { crate::advice_subject::AdviceSubject::new() }),
    // RewardAdvice
    ComClass::new(0xaa371c32, || -> Rc<dyn Object> { crate::reward_advice::RewardAdvice::new() }),
    // MySimAdvice
    ComClass::new(0x6a9335de, || -> Rc<dyn Object> { crate::my_sim::MySimAdvice::new() }),
    // AdviceNeghborDeal
    ComClass::new(0x6a3848db, || -> Rc<dyn Object> { crate::advisor_utility::AdviceNeghborDeal::new() }),
    // MySimBalloonAdvice
    ComClass::new(0x6b70efad, || -> Rc<dyn Object> { crate::my_sim_balloon_advice::MySimBalloonAdvice::new() }),
    // AdvisorUtility
    ComClass::new(0xca2c2a2f, || -> Rc<dyn Object> { crate::advisor_utility::AdvisorUtility::new() }),
    // AdvisorCityPlanning
    ComClass::new(0x2a5f877d, || -> Rc<dyn Object> { crate::advisor_city_planning::AdvisorCityPlanning::new() }),
    // CitySituationAdvice
    ComClass::new(0x8be3753b, || -> Rc<dyn Object> { crate::city_situation_advice::CitySituationAdvice::new() }),
    // TutorialSystem
    ComClass::new(0xaa3836fb, || -> Rc<dyn Object> { crate::tutorial_system::TutorialSystem::new() }),
];
