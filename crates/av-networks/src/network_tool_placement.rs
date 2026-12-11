//! Placed-network occupant filter. Also holds what this crate's occupant filter subclasses share (`pipe_tool.rs`, `subway_tool.rs`): the `Object` macro and the property-helper getters they inline.

use std::rc::Rc;

use ::av_lib::occupant_filter::OccupantFilter;
use av_iface::*;

/// `Object` of the OccupantFilter subclasses of this crate: the base's interface answers
/// Serializable, Object and OccupantFilterInterface with an `AddRef`; `AddRef` and Release are the
/// base's (`self.base`, ported in av_lib). The struct needs `me: Weak<Self>` and `base`.
macro_rules! network_filter_unknown {
    ($t:ident) => {
        impl Object for $t {
            // The interface lookup is not overridden by the subclasses; it comes from the base occupant filter. `AddRef`/`Release` are the base's reference count, so the `Object` defaults apply.
            framework::interfaces! { $t {
                dyn Serializable,
                dyn Object,
                dyn OccupantFilterInterface,
            } }
        }
        impl Serializable for $t {
            framework::delegate! { to self.base;
                /// The base's Write (version 3).
                fn write(&self, s: &dyn OStream) -> bool;
                /// The base's Read (version 3).
                fn read(&self, s: &dyn IStream) -> bool;
                /// The base's GetCLSID (none of these classes overrides it).
                fn get_gzclsid(&self) -> u32;
            }
        }
    };
}
pub(crate) use network_filter_unknown;

/// Network flags that the water and subway filters accept outright: the mask `0x1f4f` is tested against the network flags of the occupant.
pub const FILTER_NETWORK_FLAGS: u32 = 0x1f4f;

/// The occupant the original dereferences without a null check.
pub(crate) fn occ_ref(o: Option<&Rc<dyn OccupantInterface>>) -> &Rc<dyn OccupantInterface> {
    o.expect("null cISC4Occupant* (the original crashes)")
}

/// The property holder the original dereferences without a null check.
pub(crate) fn holder_ref(h: Option<&Rc<dyn PropertyHolderInterface>>) -> &Rc<dyn PropertyHolderInterface> {
    h.expect("null cISCPropertyHolder* (the original crashes)")
}

/// Reads a boolean property from a property holder, inlined as in av_automata: looks up the
/// property by id with `get_property`; if none is found it returns false and leaves `out` alone.
/// Otherwise it reads the property's value and then its boolean accessor.
pub(crate) fn get_property_value_bool(h: &dyn PropertyHolderInterface, id: u32, out: &mut bool) -> bool {
    let Some(prop) = h.get_property(id) else {
        return false;
    };
    prop.get_property_value().get_val_bool(out) != 0
}

/// Reads a property from the holder into `out` as bytes. Returns false and leaves `out` untouched if the holder has no such property. Otherwise it reads the property's variant, its uint8 reference and its element count, in that order. `out` becomes exactly `count` bytes (resized, copied, then shrunk so capacity fits length), and the result is true.
pub(crate) fn get_property_value_u8s(h: &dyn PropertyHolderInterface, id: u32, out: &mut Vec<u8>) -> bool {
    let Some(prop) = h.get_property(id) else {
        return false;
    };
    let var = prop.get_property_value();
    *out = var.uint8_values();
    out.shrink_to_fit();
    true
}

/// Placed-network occupant filter: accepts the occupants that the inner filter accepts and that are placed network occupants.
/// The inner filter is held in an `Rc`, so dropping this filter releases its reference to it.
pub struct PlacedNetworkOccupantFilter {
    /// An `OccupantFilter`, occupying the start of the struct.
    pub base: OccupantFilter,
    /// The inner filter.
    pub filter: Option<Rc<dyn OccupantFilterInterface>>,
}

impl PlacedNetworkOccupantFilter {
    /// Wraps an optional inner filter, cloning the shared reference when one is given.
    pub fn new(filter: Option<&Rc<dyn OccupantFilterInterface>>) -> Rc<Self> {
        Rc::new(Self { base: OccupantFilter::new(), filter: filter.cloned() })
    }

    /// Returns false for no occupant. Otherwise it asks the occupant whether it is a network occupant; if so, the answer is the low byte of its `IsPlaced` result.
    pub fn is_occ_placed(occ: Option<&Rc<dyn OccupantInterface>>) -> bool {
        let Some(occ) = occ else {
            return false;
        };
        match occ.as_network_occupant() {
            Some(net) => net.is_placed(),
            None => false,
        }
    }

    fn inner(&self) -> &Rc<dyn OccupantFilterInterface> {
        self.filter.as_ref().expect("null filter at +0x18 (the original crashes)")
    }
}

network_filter_unknown!(PlacedNetworkOccupantFilter);

impl OccupantFilterInterface for PlacedNetworkOccupantFilter {
    /// Accepts an occupant only if the inner filter accepts it and it is placed. The inner filter is checked first, then the placement test decides the result.
    fn is_occupant_included(&self, occupant: Option<&Rc<dyn OccupantInterface>>) -> bool {
        if !self.inner().is_occupant_included(occupant) {
            return false;
        }
        Self::is_occ_placed(occupant)
    }
    /// The base's `IsOccupantTypeIncluded` (true).
    fn is_occupant_type_included(&self, occupant_type: u32) -> bool {
        self.base.is_occupant_type_included(occupant_type)
    }
    /// Property holders are decided entirely by the inner filter, so this forwards the check to it unchanged.
    fn is_property_holder_included(&self, holder: Option<&Rc<dyn PropertyHolderInterface>>) -> bool {
        self.inner().is_property_holder_included(holder)
    }
}
