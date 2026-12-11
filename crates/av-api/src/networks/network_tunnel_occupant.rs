//! Concrete face of the tunnel occupant (pattern C in docs/ARCHITECTURE.md, "Type-safe seams"). It has no shared interface trait. Callers obtain it by querying for the type's identifier, which returns the object itself, and then call its own non-virtual methods on the result.

use crate::*;
use std::rc::Rc;

/// The type as it is handed out when queried for its identifier. Its callers are the network tool's occupant destruction and resolve routine, the traffic simulator's builder of the set of cells to be solved (the tunnel's other end), and vehicles' path setting (a tunnel test).
#[av_derive::fakeable]
pub trait NetworkTunnelOccupantInterface: Object {
    /// Returns the occupant at the far end of the tunnel, if one is set.
    fn get_other_end_occupant(&self) -> Option<Rc<dyn NetworkOccupantInterface>>;
    /// Sets the occupant at the far end of the tunnel. The previous occupant is released and the new one is held with a new reference.
    fn set_other_end_occupant(&self, other: Option<&Rc<dyn NetworkOccupantInterface>>);
    /// The tunnel portal as the network piece it is. The default is None (a double that is only a tunnel).
    fn as_network_occupant(&self) -> Option<Rc<dyn NetworkOccupantInterface>> {
        None
    }
}

/// The class IID of NetworkTunnelOccupant (`COM_CreateNetworkTunnelOccupant`'s CLSID).
pub const IID_NETWORK_TUNNEL_OCCUPANT: u32 = 0x8a4b_d52b;

framework::interface_id!(dyn NetworkTunnelOccupantInterface = IID_NETWORK_TUNNEL_OCCUPANT);
