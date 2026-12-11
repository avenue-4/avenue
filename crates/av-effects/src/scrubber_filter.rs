//! Occupant filter used by the scrubber effect.
//! Holds an occupant-filter interface, a resource reference with its count, a flags field, and minimum and maximum size limits.
//! Fields are public because the scrubber effect builds the filter inline; there is no constructor.

use std::rc::Rc;

use av_iface::*;

/// Interface ID identifying signpost occupants.
pub const IID_SIGNPOST_OCCUPANT: u32 = 0x4b44_fbe2;
/// Interface ID identifying text decal occupants.
pub const IID_TEXT_DECAL_OCCUPANT: u32 = 0x2b3b_7d86;
/// Interface ID identifying network occupants.
pub const IID_NETWORK_OCCUPANT: u32 = 0xa821_ef94;
/// Occupant type that the filter excludes when flag bit 1 is set.
pub const EXCLUDED_OCCUPANT_TYPE: u32 = 0x7475_8926;

/// `(anonymous namespace)::cScrubberFilter`.
pub struct ScrubberFilter {
    // The reference count is not kept: releasing it has no side effect.
    /// Bit 0 leaves out network occupants, bit 1 the type [`EXCLUDED_OCCUPANT_TYPE`].
    pub flags: u32,
    /// > 0 leaves out occupants whose smallest bounding-box extent is <= it.
    pub min_size: f32,
    /// > 0 leaves out occupants whose largest extent is >= it.
    pub max_size: f32,
}

impl ScrubberFilter {
    pub fn new(flags: u32, min_size: f32, max_size: f32) -> Rc<Self> {
        Rc::new(ScrubberFilter { flags, min_size, max_size })
    }
}

impl Drop for ScrubberFilter {
    /// Releases the held resource reference; nothing else is owned.
    fn drop(&mut self) {}
}

impl Object for ScrubberFilter {
    // The interface lookup: the base interface is returned for IID 1 only; AddRef and Release on it
    // have no side effect: the Object defaults.
    framework::interfaces! { ScrubberFilter {
        dyn Object,
    } }
}

impl OccupantFilterInterface for ScrubberFilter {
    /// Signposts and text decals are never included.
    /// Networks are included when flag bit 0 is set.
    /// Occupants of the excluded type are dropped when flag bit 1 is set.
    /// With a size limit set, the bounding box is read via `GetBoundingBox` into min and max, initialised to (1, 1, 1) and (0, 0, 0).
    /// The occupant is excluded when the largest extent is at least `max_size` (checked only when `max_size` > 0.0), or when `min_size` is at least the smallest extent.
    fn is_occupant_included(&self, occ: Option<&Rc<dyn OccupantInterface>>) -> bool {
        if occ.is_some_and(|o| o.as_signpost_occupant().is_some()) {
            return false;
        }
        if occ.is_some_and(|o| o.as_text_decal_occupant().is_some()) {
            return false;
        }
        if self.flags & 1 != 0 && occ.is_some_and(|o| o.as_network_occupant().is_some()) {
            return false;
        }
        if self.flags & 2 != 0 && occ.expect("cISC4Occupant*").get_type() == EXCLUDED_OCCUPANT_TYPE {
            return false;
        }
        if !(self.max_size > 0.0) && !(self.min_size > 0.0) {
            return true;
        }
        let mut min = [1.0f32, 1.0, 1.0];
        let mut max = [0.0f32, 0.0, 0.0];
        occ.expect("cISC4Occupant*").get_bounding_box(&mut min, &mut max);
        let ext = [max[0] - min[0], max[1] - min[1], max[2] - min[2]];
        if self.max_size > 0.0 {
            // std::max_element: the first of the largest.
            let mut m = usize::from(ext[1] > ext[0]);
            if ext[2] > ext[m] {
                m = 2;
            }
            if ext[m] >= self.max_size {
                return false;
            }
        }
        if self.min_size > 0.0 {
            // std::min_element: the first of the smallest.
            let mut m = usize::from(ext[0] > ext[1]);
            if ext[m] > ext[2] {
                m = 2;
            }
            if self.min_size >= ext[m] {
                return false;
            }
        }
        true
    }

    /// Always returns false, so no occupant type is included.
    fn is_occupant_type_included(&self, _a0: u32) -> bool {
        false
    }

    /// Always returns false, so property holders are never included.
    fn is_property_holder_included(&self, _a0: Option<&Rc<dyn PropertyHolderInterface>>) -> bool {
        false
    }
}
