//! Keeps the occupants whose models were not made for the zoom and rotation in its mask. The two model-maker helpers it calls are provided by av_networks.

use std::cell::Cell;
use std::rc::Rc;

use ::av_lib::occupant_filter::OccupantFilter;
use av_iface::*;
use framework::cast::*;

// Calls `get_all_model_instance_ids_occupant` from av_networks. This signature is the call shape the app-side callers use.
#[allow(clippy::too_many_arguments)]
pub fn get_all_model_instance_ids(
    out: &mut Vec<u32>,
    floats: Option<&mut Vec<f32>>,
    occ: &Rc<dyn OccupantInterface>,
    zoom: i32,
    rotation: i32,
    min_zoom: i32,
    is_mirrored: bool,
    flags: u32,
    type_id: &mut u32,
    group_id: &mut u32,
) {
    ::av_networks::model_maker_utility::get_all_model_instance_ids_occupant(
        out,
        floats,
        &**occ,
        zoom,
        rotation,
        min_zoom,
        is_mirrored,
        flags,
        Some(type_id),
        Some(group_id),
    );
}

// Lives in av_networks with the same argument order.
pub fn get_occupant_orientation_and_state(occ: &dyn OccupantInterface, orientation: &mut u32, state: &mut i32) {
    ::av_networks::model_maker_utility::get_occupant_orientation_and_state(occ, orientation, state);
}

/// ZoomRotationModelChangeOccupantFilter (sizeof 0x18).
pub struct ZoomRotationModelChangeOccupantFilter {
    pub base: OccupantFilter,
    /// Zoom bit (1 << (zoom + 2)) plus rotation bit (1 << (rotation + 7)).
    pub mask: Cell<u32>,
}

/// The zoom/rotation mask is `(1 << (zoom + 2)) + (1 << (rotation + 7))`, with `shl` taking the shift count mod 32.
pub fn zoom_rotation_mask(zoom: i32, rotation: i32) -> u32 {
    1u32.wrapping_shl(zoom.wrapping_add(2).cast_unsigned())
        .wrapping_add(1u32.wrapping_shl(rotation.wrapping_add(7).cast_unsigned()))
}

/// The placeable-object flag bits the filter tests: zoom levels created for are bits 2 to 6 (`(flags >> 2) & 0x1f`), and rotations created for are bits 7 to 10 (`(flags >> 7) & 0xf`). Bits outside `0x7fc` never matter.
pub fn placeable_bits(zoom_levels: i32, rotations: i32) -> u32 {
    ((zoom_levels.cast_unsigned() & 0x1f) << 2) | ((rotations.cast_unsigned() & 0xf) << 7)
}

/// With `v = mask & flags`, the occupant is excluded when both `v & 0x780` and `v & 0x7c` are non-zero.
pub fn included_for_flags(mask: u32, flags: u32) -> bool {
    let v = mask & flags;
    !((v.trunc::<u16>() & 0x780) != 0 && (v & 0x7c) != 0)
}

impl ZoomRotationModelChangeOccupantFilter {
    /// Builds the base occupant filter and starts the mask at zero.
    pub fn new() -> Rc<Self> {
        Rc::new(Self { base: OccupantFilter::new(), mask: Cell::new(0) })
    }
    pub fn set_zoom_and_rotation(&self, zoom: i32, rotation: i32) {
        self.mask.set(zoom_rotation_mask(zoom, rotation));
    }
}

// Tears down only the base filter. The owning `Rc` releases the allocation.

::av_lib::occupant_filter_com!(ZoomRotationModelChangeOccupantFilter, base);

impl OccupantFilterInterface for ZoomRotationModelChangeOccupantFilter {
    /// A missing occupant is not included. An occupant with no placeable object (slot 19) is included. Otherwise the result is [`included_for_flags`] applied to the mask and the object's flag bits (see [`placeable_bits`]).
    fn is_occupant_included(&self, occupant: Option<&Rc<dyn OccupantInterface>>) -> bool {
        let Some(occ) = occupant else { return false };
        let Some(po) = occ.get_placeable_object() else { return true };
        included_for_flags(
            self.mask.get(),
            placeable_bits(po.get_zoom_levels_created_for(), po.get_rotations_created_for()),
        )
    }
    /// Every occupant type is included.
    fn is_occupant_type_included(&self, _a0: u32) -> bool {
        true
    }
    /// Every property holder is included.
    fn is_property_holder_included(&self, _a0: Option<&Rc<dyn PropertyHolderInterface>>) -> bool {
        true
    }
}

// The filters test needs the city's obliterate filter: avenue src/carved_tests/ (step 3a).
