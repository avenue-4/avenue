//! The events API 1.3 adds around a route provider: the notice of a committed route (hook 76) and the ordered cost
//! adjustments asked before a search (hook 77). This file is the codec; the runtime dispatches neither yet.

use crate::types::SystemId;
use crate::wire::wire_struct;

/// The most adjustments one mod may answer to [`RouteCostTransformEvent`].
pub const MAX_COST_DELTAS: usize = 4096;

/// A route the provider of a slot answered was committed to the city (hook 76): one notice per request, after the
/// commit, in sequence order. Read only; a lost notice is followed by a resync notice.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct RouteCommittedEvent {
    /// The opaque city generation.
    pub city: u64,
    /// The provider operation the result came from.
    pub sequence: u64,
    /// The request id the result answers.
    pub request: u64,
    /// The slot's system.
    pub system: SystemId,
    /// The number of edges of the committed route.
    pub edges: u32,
    /// The route's cost in integer milli-cost, after every cost adjustment.
    pub cost_ms: u64,
    /// The changes of travel type along the route.
    pub transfers: u16,
}

/// The host publishes a new inputs revision of a route slot and asks for cost adjustments first (hook 77), on the
/// game thread. Every subscriber answers a list of [`CostDelta`], sorted by edge, each edge at most once, at most
/// [`MAX_COST_DELTAS`]; the lists compose in load order.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct RouteCostTransformEvent {
    /// The opaque city generation.
    pub city: u64,
    /// The topology revision the edges belong to.
    pub graph: u64,
    /// The inputs revision being published.
    pub inputs: u64,
}

/// One cost adjustment: a signed number of milli-cost added to the published cost of an edge.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct CostDelta {
    pub edge: u32,
    pub delta_ms: i32,
}

wire_struct!(RouteCommittedEvent { city, sequence, request, system, edges, cost_ms, transfers });
wire_struct!(RouteCostTransformEvent { city, graph, inputs });
wire_struct!(CostDelta { edge, delta_ms });

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wire::{Wire, WireError, from_bytes, to_bytes};
    use std::fmt::Debug;
    use std::fmt::Write as _;

    fn hex<T: Wire + PartialEq + Debug>(value: &T) -> String {
        let bytes = to_bytes(value);
        assert_eq!(from_bytes::<T>(&bytes).as_ref(), Ok(value));
        assert_eq!(from_bytes::<T>(&[bytes.as_slice(), &[0]].concat()), Err(WireError::Trailing));
        bytes.iter().fold(String::new(), |mut hex, byte| {
            let _ = write!(hex, "{byte:02x}");
            hex
        })
    }

    /// Behaviour: the route events and the cost adjustment encode to exactly these bytes, written out by hand.
    /// Why: the layouts are frozen for 1.x the moment they ship; an older guest refuses trailing bytes.
    #[test]
    fn the_route_event_layouts_are_pinned() {
        let committed = RouteCommittedEvent {
            city: 0x1112_1314_1516_1718,
            sequence: 3,
            request: 7,
            system: SystemId(0x0a0b_0c0d),
            edges: 41,
            cost_ms: 600_000,
            transfers: 2,
        };
        assert_eq!(
            hex(&committed),
            concat!(
                "1817161514131211",
                "0300000000000000",
                "0700000000000000",
                "0d0c0b0a",
                "29000000",
                "c027090000000000",
                "0200",
            )
        );
        let transform = RouteCostTransformEvent { city: 0x1112_1314_1516_1718, graph: 17, inputs: 5 };
        assert_eq!(hex(&transform), "181716151413121111000000000000000500000000000000");
        let delta = CostDelta { edge: 0x0102_0304, delta_ms: -300_000 };
        assert_eq!(hex(&delta), "04030201206cfbff");
        assert_eq!(hex(&vec![delta]), "0100000004030201206cfbff");
    }
}
