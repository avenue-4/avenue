//! An ambulance is an emergency vehicle with no fields of its own. The struct, the trait implementation and the method bodies all operate on `this`, as the other leaf vehicles do. The object is created together with the COM director.

use av_iface::*;

use crate::emergency_vehicle::{EmergencyVehicle, EmergencyVehicleClass};

/// The class ID for ambulances is `0x6c1acde1`.
pub const CLSID_AMBULANCE: u32 = 0x6c1a_cde1;
/// Stream version written on save and required on load.
const STREAM_VERSION: u16 = 1;

/// Ambulance (sizeof 0x450): the EmergencyVehicle base only.
pub struct Ambulance {
    pub emergency: EmergencyVehicle,
}

/// The Ambulance class beyond `EmergencyVehicleClass`.
pub trait AmbulanceClass: EmergencyVehicleClass {
    /// The embedded class.
    fn ambulance(&self) -> &Ambulance;
    /// Effective radius query. The base emergency vehicle declares it pure virtual, so this type must supply it.
    fn get_effective_radius(&self) -> f32 {
        Ambulance::get_effective_radius()
    }
}

impl Ambulance {
    /// Builds the ambulance around an emergency-vehicle base that the caller has already constructed, and sets up the dispatch tables.
    pub fn new(emergency: EmergencyVehicle) -> Self {
        Ambulance { emergency }
    }

    /// The effective radius is 80.0.
    pub fn get_effective_radius() -> f32 {
        80.0
    }

    /// The class ID is `0x6c1acde1`.
    pub fn get_gzclsid() -> u32 {
        CLSID_AMBULANCE
    }

    /// The dispatch type is 7.
    pub fn get_dispatch_type() -> u32 {
        7
    }

    /// Writes stream version 1 as a `u16`, then returns the base emergency vehicle's write result.
    pub fn write(this: &dyn AmbulanceClass, os: &dyn OStream) -> bool {
        os.set_uint16(STREAM_VERSION);
        EmergencyVehicle::write(this.as_emergency_class(), os)
    }

    /// Returns false unless the stream version is 1. Otherwise returns the base emergency vehicle's read result.
    pub fn read(this: &dyn AmbulanceClass, is: &dyn IStream) -> bool {
        let mut ver = 0u16;
        is.get_uint16(&mut ver);
        if ver != STREAM_VERSION {
            return false;
        }
        EmergencyVehicle::read(this.as_emergency_class(), is)
    }
}

impl Drop for Ambulance {
    /// Releases the two members held by the emergency-vehicle base, then tears down the vehicle base. This order is intentional; the remaining fields drop afterwards.
    fn drop(&mut self) {
        drop(self.emergency.pullover.get_mut().take());
        drop(self.emergency.lights.get_mut().take());
    }
}
