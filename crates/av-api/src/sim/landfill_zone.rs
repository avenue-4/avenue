//! The concrete landfill zone type as other crates see it, through its typed face.
//! The landfill developer hands one out from its lookup-by-cell method. The city situation manager holds it as a reference-counted handle and, when it sets a target, copies the rectangle of the zone's cell region instead of the lot's. If the zone has no cell region, no rectangle is copied.

use crate::*;

/// What lower crates read from a landfill zone.
/// The zone has no interface of its own beyond the message-target one, so this face carries the inline reads that callers make. `av_sim` implements it on its concrete zone.
#[av_derive::fakeable]
pub trait LandfillZoneInterface {
    /// The inline read of the zone's cell region pointer and its bounds (the four `i32` fields at the start of the region).
    /// Returns `None` when the region pointer is null, which callers test for.
    fn region_bounds(&self) -> Option<GridRect<i32>>;
}

/// The concrete landfill zone type of the sim crate. The developer's zone list holds these, and the lookup-by-cell returns one.
/// It is seen through its face, [`LandfillZoneInterface`].
pub type LandfillZone = dyn LandfillZoneInterface;

#[cfg(test)]
mod tests {
    //! The face as CitySituationManager uses it: held as `Rc<LandfillZone>`, its region
    //! bounds read, the null region giving none.
    use super::*;
    use std::cell::RefCell;
    use std::rc::Rc;

    struct Zone {
        region: RefCell<Option<GridRect<i32>>>,
    }
    impl LandfillZoneInterface for Zone {
        fn region_bounds(&self) -> Option<GridRect<i32>> {
            *self.region.borrow()
        }
    }

    #[test]
    fn region_bounds_through_the_alias() {
        let z = Rc::new(Zone { region: RefCell::new(Some(GridRect { x1: 3, y1: 4, x2: 9, y2: 12 })) });
        let face: Rc<LandfillZone> = z.clone();
        assert_eq!(face.region_bounds(), Some(GridRect { x1: 3, y1: 4, x2: 9, y2: 12 }));
        // The same object: the extra reference is a clone of the Rc.
        assert_eq!(Rc::strong_count(&z), 2);
        *z.region.borrow_mut() = None;
        assert_eq!(face.region_bounds(), None);
    }
}
