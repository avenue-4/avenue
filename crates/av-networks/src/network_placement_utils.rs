//! DemolishByNetworksOccupantFilter, NetworkORFilter, NetworkRoutines: port of the original game module (sheet R4-O0-06).
use av_iface::prelude::ctx;
use std::collections::BTreeSet;
use std::rc::Rc;

use av_iface::*;
use framework::cast::*;
use framework::libcxx::ByAddress;

/// The occupant type this filter accepts is the network occupant type.
pub const NETWORK_OCCUPANT_TYPE: u32 = 0xc772_bf98;

/// Returns 0 or 2 along an axis (2 when z changes), otherwise 1 or 3 based on the diagonal's slope.
pub fn get_0_to_3_direction(x1: u32, z1: u32, x2: u32, z2: u32) -> u32 {
    let axis_bit = (u32::from(z1 != z2)) << 1;
    if x1 == x2 || z1 == z2 {
        return axis_bit;
    }
    let sx = if x2 > x1 { 1 } else { -1 };
    let sz = if z2 > z1 { 1 } else { -1 };
    if sx == sz { 1 } else { 3 }
}

/// Computes the union of two rectangles: the signed minimum of the low corner and the signed maximum of the high corner. On ties the value from `b` is used.
/// Lives in this module because it is a template instance with no other owner in the crate.
pub fn union_rect(out: &mut GridRect<i32>, a: &GridRect<i32>, b: &GridRect<i32>) {
    out.x1 = if a.x1 < b.x1 { a.x1 } else { b.x1 };
    out.y1 = if a.y1 < b.y1 { a.y1 } else { b.y1 };
    out.x2 = if a.x2 > b.x2 { a.x2 } else { b.x2 };
    out.y2 = if a.y2 > b.y2 { a.y2 } else { b.y2 };
}

/// Collects the lots under the placement cells and their bounding region, and demolishes that region unless a lot cell holds a zone of type 10..15 with no occupant this filter accepts. Returns true when there are no cells.
pub fn compute_demolition_region_for_placement_cells(
    cells: &[GridPoint<i32>],
    region: &mut Option<Box<CellRegion<i32>>>,
    cost: &mut i64,
    demolished: &mut BTreeSet<ByAddress<Rc<dyn OccupantInterface>>>,
    filter: Option<&Rc<dyn OccupantFilterInterface>>,
) -> bool {
    let mut rects: Vec<GridRect<i32>> = Vec::new();
    let mut bounds = GridRect { x1: i32::MAX, y1: i32::MAX, x2: 0, y2: 0 };
    let lots = ctx().city().get_lot_manager().expect("lot manager");
    let mut result = true;
    if cells.is_empty() {
        return result;
    }
    for p in cells {
        let (x, z) = (p.x, p.y);
        if x < bounds.x1 {
            bounds.x1 = x;
        }
        if x >= bounds.x2 {
            bounds.x2 = x + 1;
        }
        if z < bounds.y1 {
            bounds.y1 = z;
        }
        if z >= bounds.y2 {
            bounds.y2 = z + 1;
        }
        if let Some(lot) = lots.get_lot(x, z, false) {
            let mut r = GridRect::default();
            lot.get_bounding_rect(&mut r);
            r.y2 = r.y2.wrapping_add(1);
            r.x2 = r.x2.wrapping_add(1);
            let b = bounds;
            union_rect(&mut bounds, &b, &r);
            rects.push(r);
        }
    }
    if bounds.x2 < bounds.x1 {
        return result;
    }
    // new CellRegion<int>: the bounds and BoolCellMap<bool>(x2 + 1 - x1, y2 + 1 - y1, false).
    let w = bounds.x2.wrapping_add(1).wrapping_sub(bounds.x1).cast_unsigned();
    let h = bounds.y2.wrapping_add(1).wrapping_sub(bounds.y1).cast_unsigned();
    let words = (h >> 5) + u32::from(h & 31 != 0);
    *region = Some(Box::new(CellRegion {
        bounds,
        unused_10: 0,
        width: w,
        height: h,
        row_word_count: words,
        rows: (0..w).map(|_| vec![0u32; words as usize]).collect(),
    }));
    let mut demolish = true;
    if !rects.is_empty() {
        let zones = ctx().zone_manager();
        let occupants = ctx().occupant_manager();
        let mut mask: u32 = 0;
        for r in &rects {
            let mut x = r.x1;
            while x < r.x2 {
                let mut z = r.y1;
                while z < r.y2 {
                    let zone = zones.get_zone_type(x, z);
                    if zone != 0 {
                        let mut occ: Option<Rc<dyn OccupantInterface>> = None;
                        if !occupants.get_first_occupant_by_standard_city_cell_filter(&mut occ, x, z, filter) {
                            let reg = region.as_mut().unwrap();
                            let dx = (x.cast_unsigned()).wrapping_sub(reg.bounds.x1.cast_unsigned());
                            let dz = (z.cast_unsigned()).wrapping_sub(reg.bounds.y1.cast_unsigned());
                            reg.rows[dx as usize][(dz >> 5) as usize] |= 1u32 << (dz & 31);
                            mask |= 1u32.wrapping_shl(zone.cast_unsigned());
                        }
                        // The occupant is dropped here, which releases its Rc reference.
                        drop(occ);
                    }
                    z += 1;
                }
                x += 1;
            }
        }
        demolish = ((mask >> 8).trunc::<u8>() & 0xfc) == 0;
    }
    if demolish {
        *cost = 0;
        let f = DemolishByNetworksOccupantFilter::new();
        let f: Rc<dyn OccupantFilterInterface> = f;
        let dem = ctx().demolition();
        result = dem.demolish_region(
            false,
            region.as_ref().unwrap(),
            Demolition_PrivilegeType(1),
            0x2001,
            false,
            Some(&f),
            Some(cost),
            Some(demolished),
            None,
            0,
            0,
        );
    } else {
        result = false;
    }
    result
}

/// Walks both sets in address order. An occupant only in `old` gets `SetHighlight(0, false)`, one only in `new` gets `SetHighlight(5, false)`, and one in both is left alone.
pub fn update_highlights(
    old: &BTreeSet<ByAddress<Rc<dyn OccupantInterface>>>,
    new: &BTreeSet<ByAddress<Rc<dyn OccupantInterface>>>,
) {
    let mut a = old.iter().peekable();
    let mut b = new.iter().peekable();
    while let (Some(x), Some(y)) = (a.peek(), b.peek()) {
        match (*x).cmp(*y) {
            std::cmp::Ordering::Less => {
                x.0.set_highlight(0, false);
                a.next();
            }
            std::cmp::Ordering::Greater => {
                y.0.set_highlight(5, false);
                b.next();
            }
            std::cmp::Ordering::Equal => {
                a.next();
                b.next();
            }
        }
    }
    for x in a {
        x.0.set_highlight(0, false);
    }
    for y in b {
        y.0.set_highlight(5, false);
    }
}

/// An occupant filter that takes network occupants with any of the
/// flags in `flags`.
pub struct NetworkORFilter {
    pub flags: u32,
}

impl NetworkORFilter {
    /// The flags field is left at its zeroed default.
    pub fn new() -> Rc<Self> {
        Self::with_flags(0)
    }
    /// Creates the filter with the given flags.
    pub fn with_flags(flags: u32) -> Rc<Self> {
        Rc::new(Self { flags })
    }
}

// Nothing needs tearing down beyond the base; Rust's drop handles it.

::av_lib::occupant_filter_com!(NetworkORFilter, unknown);
::av_lib::occupant_filter_com!(DemolishByNetworksOccupantFilter, unknown);

impl OccupantFilterInterface for NetworkORFilter {
    /// Includes an occupant only if it is a network occupant and has any network flag set. The network-occupant interface is obtained with an interface lookup.
    fn is_occupant_included(&self, occupant: Option<&Rc<dyn OccupantInterface>>) -> bool {
        let occ = occupant.expect("null occupant (a crash in the original)");
        if occ.get_type() != NETWORK_OCCUPANT_TYPE {
            return false;
        }
        match occ.as_network_occupant() {
            Some(n) => n.has_any_network_flag(self.flags),
            None => false,
        }
    }
    /// Accepts every occupant type.
    fn is_occupant_type_included(&self, _a0: u32) -> bool {
        true
    }
    /// Property holder inclusion uses the base filter's behaviour.
    fn is_property_holder_included(&self, holder: Option<&Rc<dyn PropertyHolderInterface>>) -> bool {
        OccupantFilterInterface::is_property_holder_included(&::av_lib::occupant_filter::OccupantFilter::new(), holder)
    }
}

/// The occupant filter of demolition by networks: takes the occupants that are not themselves
/// pieces of a network.
pub struct DemolishByNetworksOccupantFilter {}

impl DemolishByNetworksOccupantFilter {
    /// Constructed inline within the demolition region computation.
    pub fn new() -> Rc<Self> {
        Rc::new(Self {})
    }
}

impl OccupantFilterInterface for DemolishByNetworksOccupantFilter {
    /// Includes the occupant only if it is not a network piece: a road, rail, pipe or subway piece, the surface connection of an underground one, or a power line or pole.
    fn is_occupant_included(&self, occupant: Option<&Rc<dyn OccupantInterface>>) -> bool {
        let occ = occupant.expect("null occupant (a crash in the original)");
        let network_piece = occ.as_network_occupant().is_some()
            || occ.as_power_line_occupant().is_some()
            || occ.as_power_pole_occupant().is_some()
            || occ.underground_piece_kind().is_some();
        !network_piece
    }
    fn is_occupant_type_included(&self, _a0: u32) -> bool {
        true
    }
    fn is_property_holder_included(&self, holder: Option<&Rc<dyn PropertyHolderInterface>>) -> bool {
        OccupantFilterInterface::is_property_holder_included(&::av_lib::occupant_filter::OccupantFilter::new(), holder)
    }
}

#[cfg(test)]
mod tests_placement;
