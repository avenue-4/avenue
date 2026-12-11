//! The construction crew as the network-manager interfaces see it: this trait is the face they use.
//! The manager registers and unregisters crews, holding them in a vector. Its message handler calls shutdown on the first crew until the vector is empty.

use crate::*;

/// The crew's own virtual slots. Slots 0 to 2 are the base-interface methods and slot 3 is message dispatch. The concrete type in `av_networks` implements this trait.
#[av_derive::fakeable]
pub trait NetworkConstructionCrewInterface: Object + framework::message2::MessageTarget2Interface {
    /// `init` takes an unsigned int, two floats, two unsigned ints and a path-type value.
    #[allow(clippy::too_many_arguments)]
    fn init(
        &self,
        kind: u32,
        speed: f32,
        rate: f32,
        vehicle_a: u32,
        vehicle_b: u32,
        path_type: PathInfoPathType,
    ) -> bool;
    /// `shutdown`, which the manager calls on each registered crew until none remain.
    fn shutdown(&self) -> bool;
    /// One-time static initialisation.
    fn static_init(&self) -> bool;
    /// One-time static teardown, the counterpart of static init.
    fn static_shutdown(&self) -> bool;
}
