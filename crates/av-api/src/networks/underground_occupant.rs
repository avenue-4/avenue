//! UndergroundOccupant (`Networks`) as the other modules reach it: the slots Networks'
//! underground tool and TerrainView3D call, behind the IID its interface answers.
//! Moved down from `av_networks::underground_connection_occupant` (docs/ARCHITECTURE-TARGET.md
//! §1.3, fix 1) so the terrain view reaches it without naming the networks crate.

use crate::*;
use std::rc::Rc;

/// Interface ID under which the underground occupant answers the interface lookup (`0x4a10_afc2`).
pub const IID_UNDERGROUND_OCCUPANT: u32 = 0x4a10_afc2;

/// The slots of UndergroundOccupant called from outside the class (the underground network
/// tool, the network manager, the terrain view). The whole occupant implements it and answers
/// [`IID_UNDERGROUND_OCCUPANT`].
pub trait UndergroundOccupant {
    /// Reports the three hidden-triangle flags through the out parameters.
    fn get_hidden_triangles(&self, a: &mut bool, b: &mut bool, c: &mut bool);
    /// Notifies the occupant that its model state has changed; `changed` says whether it did.
    fn model_state_changed(&self, changed: bool);
    /// Returns the occupant's cell coordinates (x, z). Connection message handling compares these against the stored cell fields.
    fn get_cell(&self, x: &mut i32, z: &mut i32);
    /// Called when the connection itself is the one being inserted.
    fn slot_108(&self, v: bool);
    /// The occupant subobject that Write hands to the serializer.
    fn as_occupant(&self) -> Rc<dyn OccupantInterface>;
    /// Fills the query data. The final float is the value piece-model creation keeps as the bottom height.
    /// `c` is a 16-byte buffer owned by the caller.
    fn get_query_data(&self, a: &mut u32, b: &mut i32, c: &mut [f32; 4], d: &mut f32);
}
framework::interface_id!(dyn UndergroundOccupant = IID_UNDERGROUND_OCCUPANT);

/// Hidden-triangle flags for a connection occupant. It reads no occupant state, so it is a free function.
/// Plumbing info drawing calls it directly, not through a virtual call, on the connection found by the pipe connection lookup. This body is the connection occupant's own implementation.
pub fn underground_connection_hidden_triangles(a: &mut bool, b: &mut bool, c: &mut bool) {
    *a = false;
    *b = true;
    *c = true;
}
