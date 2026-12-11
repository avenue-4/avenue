//! COMDirector factories for the classes of this group (task J1-F-adv). Same format as
//! `classes.rs`: `CLSID => com_factory!(<port's ctor>)`. Each ctor is the original's `COM_Create<Class>`
//! (`new` with count 0); the class's interface lookup is in `av_advisors`.

use framework::class_registry::ClassObjectFactory;

use crate::com_factory;

pub fn factory(clsid: u32) -> Option<ClassObjectFactory> {
    Some(match clsid {
        // Registers the Advisor component with the COM component factory; it has its own constructor.
        0xeac937b4 => com_factory!(::av_advisors::advisor::AdvisorObject::new()),
        // Registers the safety advisor component with the COM component factory.
        0xea19e825 => com_factory!(::av_advisors::advisor_safety::AdvisorSafety::new()),
        // Registers the traffic advisor component with the COM component factory.
        0x4a3ad3e1 => com_factory!(::av_advisors::advisor_traffic::AdvisorTraffic::new()),
        // Registers the finance advisor component with the COM component factory.
        0xaa5292d7 => com_factory!(::av_advisors::advisor_finance::AdvisorFinance::new()),
        // Registers the HQ advisor component with the COM component factory.
        0x6a5f8755 => com_factory!(::av_advisors::advisor_hq::AdvisorHQ::new()),
        // Registers the base advisor component with the COM component factory; it has its own constructor.
        0xca09f543 => com_factory!(::av_advisors::advisor::AdvisorBaseObject::new()),
        // Registers the city situations advisor component with the COM component factory.
        0x4be372cd => com_factory!(::av_advisors::advisor_city_situations::AdvisorCitySituations::new()),
        // Registers the My Sim component with the COM component factory; it has its own constructor.
        0x4a1dbbbf => com_factory!(::av_advisors::my_sim::MySim::gzcom_create()),
        // Registers the My Sim dispatch component with the COM component factory, creating it by calling its constructor with 0.
        0xcbc14674 => com_factory!(::av_advisors::my_sim_dispatch::MySimDispatch::gzcom_create()),
        // Registers the My Street Sim component with the COM component factory; it has its own constructor.
        0x0bf606a5 => com_factory!(::av_advisors::my_street_sim::MyStreetSim::gzcom_create()),
        _ => return None,
    })
}
