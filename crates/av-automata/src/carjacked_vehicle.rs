//! A vehicle that leaves town at once, playing the sims model and its siren.
//! It adds no fields beyond the base vehicle. The struct, the class-slot trait and the method bodies all operate on `this`, as the other leaf vehicles do.

use av_iface::*;

use crate::vehicle::{Vehicle, VehicleClass};

/// Class ID identifying this vehicle type.
pub const CLSID_CARJACKED_VEHICLE: u32 = 0xcbb3_2b0a;
/// Stream format version: written by `write` and required by `read`.
const STREAM_VERSION: u16 = 1;
/// Persistence key of the sims model played on the vehicle: `{0x5ad0e817, 0xbadb57f1, 0x112a0000}`.
pub const SIMS_MODEL_KEY: PersistResourceKey =
    PersistResourceKey { type_id: 0x5ad0_e817, group_id: 0xbadb_57f1, instance_id: 0x112a_0000 };
/// Sound effect started when the vehicle is initialised.
pub const CARJACKED_SFX: u32 = 0xcbc1_7ddf;
/// Time in seconds passed to the animation attach call.
const ATTACH_TIME: f32 = 5.0;

/// CarjackedVehicle (sizeof 0x428): the Vehicle base only.
pub struct CarjackedVehicle {
    pub vehicle: Vehicle,
}

/// The slots CarjackedVehicle calls on `this` beyond `VehicleClass`.
pub trait CarjackedVehicleClass: VehicleClass {
    /// The embedded class.
    fn carjacked(&self) -> &CarjackedVehicle;
    /// The object as this trait.
    fn as_carjacked_class(&self) -> &dyn CarjackedVehicleClass;
    /// Leaves town immediately, using the base vehicle behaviour shared with [`crate::getaway_van::vehicle_skip_town`].
    fn skip_town(&self) {
        crate::getaway_van::vehicle_skip_town(self.as_vehicle_class());
    }
}

impl CarjackedVehicle {
    /// Builds on a base vehicle supplied by the caller, with a null model and an all-zero key `{0, 0, 0}`, and sets up the class tables.
    pub fn new(vehicle: Vehicle) -> Self {
        CarjackedVehicle { vehicle }
    }

    /// Class ID identifying this vehicle type.
    pub fn get_gzclsid() -> u32 {
        CLSID_CARJACKED_VEHICLE
    }

    /// Initialises the vehicle. Returns false if the automaton's post-init fails.
    /// Otherwise it makes the vehicle leave town, attaches the sims model animation (`SIMS_MODEL_KEY`, looping, with a 5.0 second time), starts `CARJACKED_SFX`, and returns true.
    pub fn post_init(this: &dyn CarjackedVehicleClass) -> bool {
        if !this.automaton().post_init(this.as_class()) {
            return false;
        }
        this.skip_town();
        this.attach_anim(&SIMS_MODEL_KEY, AnimInfo_ePlayMode(1), true, ATTACH_TIME);
        this.start_sfx(CARJACKED_SFX);
        true
    }

    /// Writes the stream version as a 16-bit value, then returns the base vehicle's write result.
    pub fn write(this: &dyn CarjackedVehicleClass, os: &dyn OStream) -> bool {
        os.set_uint16(STREAM_VERSION);
        Vehicle::write(this.as_vehicle_class(), os)
    }

    /// Reads the stream. Returns false unless the version is 1; otherwise returns the base vehicle's read result.
    pub fn read(this: &dyn CarjackedVehicleClass, is: &dyn IStream) -> bool {
        let mut v = 0u16;
        is.get_uint16(&mut v);
        if v != STREAM_VERSION {
            return false;
        }
        Vehicle::read(this.as_vehicle_class(), is)
    }
}
