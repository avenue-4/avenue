//! Parts: what a mod attaches to one kind of game object. Every method has an empty default, so a Part
//! implements only what it needs. They are called on the sim thread.

use crate::host::SimHost;
use crate::types::{CellXZ, ObjRef, VehicleId};

/// Attached to a lot configuration.
pub trait LotPart: Send + Sync {
    fn placed(&self, _host: &mut dyn SimHost, _lot: ObjRef) {}
    fn removed(&self, _host: &mut dyn SimHost, _lot: ObjRef) {}
}

/// Attached to a building type.
pub trait BuildingPart: Send + Sync {
    fn built(&self, _host: &mut dyn SimHost, _building: ObjRef) {}
    fn demolished(&self, _host: &mut dyn SimHost, _building: ObjRef) {}
}

/// Attached to a network type.
pub trait NetworkPart: Send + Sync {
    fn changed(&self, _host: &mut dyn SimHost, _cell: CellXZ) {}
}

/// Attached to a vehicle type.
pub trait VehiclePart: Send + Sync {
    fn spawned(&self, _host: &mut dyn SimHost, _vehicle: VehicleId) {}
    fn despawned(&self, _host: &mut dyn SimHost, _vehicle: VehicleId) {}
}
