//! A mass transit train: a train with no members of its own that stops at stations (state 30) at the end of a lot or a station building. The struct, the trait and the bodies operate on `this`, like the other leaf types. The COM director creates the object.

use av_iface::prelude::ctx;
use std::rc::Rc;

use av_iface::*;

use crate::traffic_automata::TrafficAutomaton;
use crate::train::{Train, TrainClass};
use framework::cast::*;

/// Returns the class ID, 0x4c22ae53.
pub const CLSID_MASS_TRANSIT_TRAIN: u32 = 0x4c22_ae53;
/// Stream version: written on save and required to be 1 on load.
const STREAM_VERSION: u16 = 1;
/// State 30 is the station stop, pushed with the arguments NULL, 5000.0, false, 0, 0x0c16dc50, NULL.
const STATE_STOP_AT_STATION: u32 = 30;
const STOP_TIME: f32 = 5000.0;
const STOP_DATA: u32 = 0x0c16_dc50;
/// Behavior value 16 skips the station check.
const BEHAVIOR_SKIP: u32 = 16;
/// The occupant groups of a station building (`HandleExitNetwork`: 0x1303, then 0x1307).
const GROUP_STATION_A: u32 = 0x1303;
const GROUP_STATION_B: u32 = 0x1307;

/// MassTransitTrain (sizeof 0x478): the Train base only.
pub struct MassTransitTrain {
    pub train: Train,
}

/// The MassTransitTrain class beyond `TrainClass`.
pub trait MassTransitTrainClass: TrainClass {
    /// The embedded class.
    fn mass_transit_train(&self) -> &MassTransitTrain;
    /// The object as this trait.
    fn as_mass_transit_train_class(&self) -> &dyn MassTransitTrainClass;
}

/// The cell ahead of `(x, z)` in the direction given by the low byte of the path key: 0 is x-1, 1 is z-1, 2 is x+1, 3 is z+1. Any other value leaves the cell unchanged.
pub fn next_cell(dir: u8, x: i32, z: i32) -> (i32, i32) {
    match dir {
        0 => (x.wrapping_sub(1), z),
        1 => (x, z.wrapping_sub(1)),
        2 => (x.wrapping_add(1), z),
        3 => (x, z.wrapping_add(1)),
        _ => (x, z),
    }
}

impl MassTransitTrain {
    /// Builds the train on top of a base train created with no owner and a zero key `{0, 0, 0}`, which the caller supplies. Also sets up the vtables.
    pub fn new(train: Train) -> Self {
        MassTransitTrain { train }
    }

    /// Returns the class ID, 0x4c22ae53.
    pub fn get_gzclsid() -> u32 {
        CLSID_MASS_TRANSIT_TRAIN
    }

    /// Initialises the train by delegating to the base train's init.
    pub fn init(this: &dyn MassTransitTrainClass) -> bool {
        Train::init(this.as_train_class())
    }

    /// Shuts the train down by delegating to the base train's shutdown.
    pub fn shutdown(this: &dyn MassTransitTrainClass) -> bool {
        Train::shutdown(this.as_train_class())
    }

    /// Per-tick update while stopped at a station; delegates to the traffic automaton's stop-at-station tick.
    pub fn do_stop_at_station_tick(this: &dyn MassTransitTrainClass, dt: f32) -> bool {
        TrafficAutomaton::do_stop_at_station_tick(this.as_traffic_class(), dt)
    }

    /// Answers the base train's destination choice. Unless the behavior is 16 or the flag check is set, and a lot manager is present, it looks at the cell at the path position and the cell ahead of it along the path key's direction. If there is a lot at the current cell and none at the next, it pushes the station stop. The position-to-cell conversion has no null check.
    pub fn choose_new_destination(this: &dyn MassTransitTrainClass) -> bool {
        let r = Train::choose_new_destination(this.as_train_class());
        if this.get_behavior() == BEHAVIOR_SKIP {
            return r;
        }
        if this.check_automata_flag(1) {
            return r;
        }
        let Some(lm) = ctx().try_lot_manager() else { return r };
        let city = ctx().city();
        let pos = this.vehicle().path_pos();
        let (mut x, mut z) = (0i32, 0i32);
        city.position_to_cell(pos.x, pos.z, &mut x, &mut z);
        let (nx, nz) = next_cell(this.traffic().rd(|s| s.path_key).trunc::<u8>(), x, z);
        if lm.get_lot(x, z, false).is_none() {
            return r;
        }
        if lm.get_lot(nx, nz, false).is_some() {
            return r;
        }
        this.push_state(STATE_STOP_AT_STATION, None, STOP_TIME, false, 0, STOP_DATA, None);
        r
    }

    /// For a lot with a building whose occupant is in group 0x1303 or 0x1307, tries to choose a random path for that occupant with the key. If that succeeds, pushes the station stop and returns true. Otherwise defers to the base train's handler.
    pub fn handle_exit_network(
        this: &dyn MassTransitTrainClass,
        occ: Option<&Rc<dyn NetworkOccupantInterface>>,
        key: u32,
        lot: Option<&Rc<dyn LotInterface>>,
        rect: &GridRect<i32>,
    ) -> bool {
        if let Some(l) = lot
            && let Some(b) = l.get_building()
        {
            let o = b.as_occupant();
            if o.is_occupant_group(GROUP_STATION_A) || o.is_occupant_group(GROUP_STATION_B) {
                // `choose_random_path` is inherited from the traffic automaton.
                if this.choose_random_path(occ, key) {
                    this.push_state(STATE_STOP_AT_STATION, None, STOP_TIME, false, 0, STOP_DATA, None);
                    return true;
                }
            }
        }
        Train::handle_exit_network(this.as_train_class(), occ, key, lot, rect)
    }

    /// Writes stream version 1, then the base train's data, and returns the base train's result.
    pub fn write(this: &dyn MassTransitTrainClass, os: &dyn OStream) -> bool {
        os.set_uint16(STREAM_VERSION);
        Train::write(this.as_train_class(), os)
    }

    /// Returns false unless the stream version is 1. Otherwise returns the base train's read result.
    pub fn read(this: &dyn MassTransitTrainClass, is: &dyn IStream) -> bool {
        let mut ver = 0u16;
        is.get_uint16(&mut ver);
        if ver != STREAM_VERSION {
            return false;
        }
        Train::read(this.as_train_class(), is)
    }
}

impl Drop for MassTransitTrain {
    /// Releases the owned object, frees the cars list, then drops the vehicle base, in that order. The remaining fields drop afterwards.
    fn drop(&mut self) {
        drop(self.train.tail_network_occupant.get_mut().take());
        drop(std::mem::take(self.train.cars.get_mut()));
    }
}

#[cfg(test)]
mod tests_r_o4_01 {
    use super::*;

    /// Switches on the path key's low byte; values 0 to 3 select a direction.
    #[test]
    fn next_cell_matches_switch() {
        assert_eq!(next_cell(0, 5, 7), (4, 7));
        assert_eq!(next_cell(1, 5, 7), (5, 6));
        assert_eq!(next_cell(2, 5, 7), (6, 7));
        assert_eq!(next_cell(3, 5, 7), (5, 8));
        assert_eq!(next_cell(4, 5, 7), (5, 7));
        assert_eq!(next_cell(255, 5, 7), (5, 7));
        assert_eq!(STOP_DATA, 202_824_784);
    }
}
