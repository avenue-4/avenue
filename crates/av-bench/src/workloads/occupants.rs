//! The occupant manager's spatial index: occupants moving between its 64 m cells (every vehicle,
//! pedestrian and animated prop each tick) and bounding-box queries over it (picking, rendering,
//! simulators looking for what stands in an area).

use std::cell::Cell;
use std::collections::BTreeSet;
use std::hint::black_box;
use std::rc::Rc;

use av_api::{
    GridRect, OccupantInterface, OccupantManagerInterface, PlaceableObject3DInterface, PropertyHolderInterface,
};
use av_city::occupant_manager::OccupantManager;
use av_lib::property::PropertyHolder;
use framework::Object;

use super::Lcg;
use crate::harness::{BenchSpec, FOLD_SEED, Iteration, fold};

/// The city side in metres: a large city, 64 x 64 manager cells.
const CITY_SIZE: f32 = 4096.0;
/// Occupants in the city.
const POPULATION: usize = 20_000;
/// Occupants moved per iteration; each moves one manager cell east and back.
const MOVERS: usize = 2_000;
/// Box queries per iteration, and the side of each box in metres.
const QUERIES: usize = 256;
const QUERY_SIZE: f32 = 256.0;

pub fn specs() -> Vec<BenchSpec> {
    vec![
        BenchSpec { name: "occupant_spatial_ops/move_2k_of_20k", ops_per_iter: 2 * MOVERS as u64, build: moves },
        BenchSpec { name: "occupant_spatial_ops/bbox_query_256m_of_20k", ops_per_iter: QUERIES as u64, build: queries },
    ]
}

/// An occupant reduced to what the manager reads and writes: its type, bounding box, flags and the
/// manager's cell box. The property holder only has to exist; the manager never reads it.
pub(crate) struct BenchOccupant {
    serial: u64,
    bounds: Cell<([f32; 3], [f32; 3])>,
    flags: Cell<u32>,
    manager_box: Cell<Option<[u8; 4]>>,
    holder: Rc<PropertyHolder>,
}

impl BenchOccupant {
    fn shift_x(&self, dx: f32) {
        let (mut lo, mut hi) = self.bounds.get();
        lo[0] += dx;
        hi[0] += dx;
        self.bounds.set((lo, hi));
    }
}

impl Object for BenchOccupant {}

impl OccupantInterface for BenchOccupant {
    fn init(&self) -> bool {
        true
    }
    fn shutdown(&self) -> bool {
        true
    }
    fn is_initialized(&self) -> bool {
        true
    }
    fn as_property_holder(&self) -> Option<Rc<dyn PropertyHolderInterface>> {
        Some(self.holder.clone())
    }
    fn get_type(&self) -> u32 {
        0
    }
    fn get_position(&self, out_position: &mut [f32; 3]) {
        let (lo, hi) = self.bounds.get();
        *out_position = [0, 1, 2].map(|i| (lo[i] + hi[i]) * 0.5);
    }
    fn set_position(&self, _: &[f32; 3]) {}
    fn get_bounding_box(&self, out_min: &mut [f32; 3], out_max: &mut [f32; 3]) {
        (*out_min, *out_max) = self.bounds.get();
    }
    fn get_bounding_city_cells(&self, out_rect: &mut GridRect<i32>) {
        *out_rect = GridRect::default();
    }
    fn set_removal_flags(&self, _: i32) {}
    fn unset_removal_flags(&self, _: i32) {}
    fn can_remove(&self, _: i32) -> bool {
        true
    }
    fn post_occupant_message(&self, _: u32, _: u32) {}
    fn get_highlight(&self) -> i32 {
        0
    }
    fn set_highlight(&self, _: i32, _: bool) {}
    fn set_visibility(&self, _: bool, _: bool) {}
    fn get_placeable_object(&self) -> Option<Rc<dyn PlaceableObject3DInterface>> {
        None
    }
    fn get_or_create_placeable_object(&self) -> Option<Rc<dyn PlaceableObject3DInterface>> {
        None
    }
    fn set_placeable_object(&self, _: Option<&Rc<dyn PlaceableObject3DInterface>>) {}
    fn is_occupant_group(&self, _: u32) -> bool {
        false
    }
    fn add_occupant_group(&self, _: u32) {}
    fn get_occupant_groups(&self, _: &mut BTreeSet<u32>) -> bool {
        false
    }
    fn get_occupant_manager_b_box(&self, out_values: &mut [u8; 4]) -> bool {
        self.manager_box.get().map(|b| *out_values = b).is_some()
    }
    fn set_occupant_manager_b_box(&self, values: &[u8; 4]) {
        self.manager_box.set(Some(*values));
    }
    fn get_lot_tag(&self, _: &mut u32) -> bool {
        false
    }
    fn set_lot_tag(&self, _: u32) {}
    fn set_flag(&self, flag: u32) {
        self.flags.set(self.flags.get() | flag);
    }
    fn set_all_flags(&self, all_flags: u32) {
        self.flags.set(all_flags);
    }
    fn clear_flag(&self, value: u32) {
        self.flags.set(self.flags.get() & !value);
    }
    fn is_flag_set(&self, flag: u32) -> bool {
        self.flags.get() & flag != 0
    }
    fn get_flags(&self) -> u32 {
        self.flags.get()
    }
    fn creation_serial(&self) -> u64 {
        self.serial
    }
}

/// A manager for the city with `POPULATION` occupants inserted: 16 m footprints of varied height,
/// spread uniformly, with one in eight 48 m wide so it spans several cells.
pub(crate) fn populated() -> (Rc<OccupantManager>, Vec<Rc<BenchOccupant>>) {
    let manager = OccupantManager::new();
    assert!(manager.set_city_size(CITY_SIZE, CITY_SIZE));
    assert!(manager.init());
    let holder = PropertyHolder::new().into_rc();
    let mut rng = Lcg(0x5eed);
    let mut occupants = Vec::with_capacity(POPULATION);
    for serial in 0..POPULATION as u64 {
        let x = to_metres(rng.below(4000));
        let z = to_metres(rng.below(4000));
        let width = if serial % 8 == 0 { 48.0 } else { 16.0 };
        let height = to_metres(4 + rng.below(60));
        let occupant = Rc::new(BenchOccupant {
            serial,
            bounds: Cell::new(([x, 0.0, z], [x + width, height, z + 16.0])),
            flags: Cell::new(0),
            manager_box: Cell::new(None),
            holder: holder.clone(),
        });
        let dynamic: Rc<dyn OccupantInterface> = occupant.clone();
        assert!(manager.insert_occupant(Some(&dynamic), 0), "occupant {serial} inserted");
        occupants.push(occupant);
    }
    (manager, occupants)
}

// Metre coordinates below 4096 are exact in f32.
#[allow(clippy::cast_precision_loss)]
fn to_metres(v: u32) -> f32 {
    v as f32
}

/// Every eighth occupant hops one manager cell east and back, so each move changes its cells.
fn moves() -> Iteration {
    let (manager, occupants) = populated();
    let movers: Vec<Rc<dyn OccupantInterface>> =
        occupants.iter().step_by(POPULATION / MOVERS).map(|o| Rc::clone(o) as Rc<dyn OccupantInterface>).collect();
    let concrete: Vec<Rc<BenchOccupant>> = occupants.iter().step_by(POPULATION / MOVERS).cloned().collect();
    Box::new(move || {
        let mut moved = 0u64;
        for (occupant, dynamic) in concrete.iter().zip(&movers) {
            occupant.shift_x(64.0);
            moved += u64::from(manager.move_occupant(Some(black_box(dynamic)), false));
            occupant.shift_x(-64.0);
            moved += u64::from(manager.move_occupant(Some(black_box(dynamic)), false));
        }
        fold(FOLD_SEED, moved)
    })
}

/// Boxes of 256 m spread over the city, each collecting every occupant it overlaps.
fn queries() -> Iteration {
    let (manager, occupants) = populated();
    let mut rng = Lcg(0xb0c5);
    let boxes: Vec<([f32; 3], [f32; 3])> = (0..QUERIES)
        .map(|_| {
            let (x, z) = (to_metres(rng.below(3800)), to_metres(rng.below(3800)));
            ([x, -1000.0, z], [x + QUERY_SIZE, 1000.0, z + QUERY_SIZE])
        })
        .collect();
    let mut found: Vec<Rc<dyn OccupantInterface>> = Vec::new();
    Box::new(move || {
        // The occupants stay alive for as long as the manager holds them.
        let _ = &occupants;
        let mut hash = FOLD_SEED;
        for (min, max) in &boxes {
            found.clear();
            manager.get_occupants_by_b_box(&mut found, Some(black_box(min)), Some(black_box(max)), 0, u32::MAX);
            hash = fold(hash, found.len() as u64);
            hash = found.iter().fold(hash, |h, o| fold(h, o.creation_serial()));
        }
        found.clear();
        hash
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Behaviour: every occupant is indexed, and a move to the next cell and back both succeed.
    /// Why: a move the manager refuses returns early and would measure nothing.
    #[test]
    fn moves_change_cells_and_succeed() {
        let (manager, occupants) = populated();
        let o = &occupants[0];
        let dynamic: Rc<dyn OccupantInterface> = o.clone();
        let before = o.manager_box.get().unwrap();
        o.shift_x(64.0);
        assert!(manager.move_occupant(Some(&dynamic), false));
        assert_ne!(o.manager_box.get().unwrap(), before);
        o.shift_x(-64.0);
        assert!(manager.move_occupant(Some(&dynamic), false));
        assert_eq!(o.manager_box.get().unwrap(), before);
    }

    /// Behaviour: a 256 m box finds the occupants whose footprints overlap it, and only those.
    /// Why: the query must do real filtering work over a populated index.
    #[test]
    fn a_box_query_finds_exactly_the_overlapping_occupants() {
        let (manager, occupants) = populated();
        let (min, max) = ([1000.0, -1000.0, 1000.0], [1256.0, 1000.0, 1256.0]);
        let mut found = Vec::new();
        assert!(manager.get_occupants_by_b_box(&mut found, Some(&min), Some(&max), 0, u32::MAX));
        let mut got: Vec<u64> = found.iter().map(|o| o.creation_serial()).collect();
        got.sort_unstable();
        let expected: Vec<u64> = occupants
            .iter()
            .filter(|o| {
                let (lo, hi) = o.bounds.get();
                lo[0] < max[0] && min[0] < hi[0] && lo[2] < max[2] && min[2] < hi[2]
            })
            .map(|o| o.serial)
            .collect();
        assert!(expected.len() > 50, "the box should hold a few dozen occupants");
        assert_eq!(got, expected);
    }
}
