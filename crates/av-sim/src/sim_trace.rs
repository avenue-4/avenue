//! Observation points for the test harness: the tract developer's growth decisions and the residential
//! simulator's population, coverage and grade passes, reported as typed events to a function the test kernel
//! installs (`av_test::sim_trace`). A normal game run installs none: each point then costs one thread-local read.
//! An observer only reads the state the event points at; nothing here changes the simulation, reads the clock or
//! draws a random number.

use std::cell::RefCell;
use std::rc::Rc;

use av_iface::*;

use crate::residential_simulator::ResidentialSimulator;
use crate::tract_developer::{CandidateLot, TractDeveloper};

/// One step of a tract developer's growth pass.
pub enum GrowthEvent<'a> {
    /// `Grow` starts on a growth profile (its developer, tract and stage).
    GrowBegin(&'a BuildingDevelopmentSimulator_GrowthProfile),
    /// `Grow` returns the capacity it built; `any_built` is the flag it hands back.
    GrowEnd { built: i32, any_built: bool },
    /// `IsLotSuitable` returned `outcome` for `lot`.
    LotSuitable { lot: &'a dyn LotInterface, remember: bool, outcome: i32 },
    /// `ScoreCandidateLots` finished: the developer's candidate list holds the scores, in list order.
    Scored,
    /// `PickBuilding`, `Build` or `BuildFarm` starts on a candidate (after the sort of the candidate list).
    BuildStart,
    /// `PickBuilding` returned `outcome` for `candidate`.
    Picked { candidate: &'a CandidateLot, outcome: i32 },
    /// `Build` (`BuildFarm` when `farm`) returned `outcome` for `candidate`.
    Built { candidate: &'a CandidateLot, outcome: i32, farm: bool },
}

/// One step of the residential simulator's monthly passes.
pub enum ResidentialEvent<'a> {
    /// `DoPopulationChange` starts on tract (x, z).
    PopulationChangeBegin { x: u32, z: u32 },
    /// `DoPopulationChange` finished on tract (x, z).
    PopulationChangeEnd { x: u32, z: u32 },
    /// `UpdateCoverageMap` finished on `grids[index]` (the school maps when `school`, else the hospital maps).
    CoverageUpdated { grids: &'a [Option<Rc<dyn SimGridInterface<u8>>>], index: i32, school: bool },
    /// `ComputeOccupantGrade` starts: the grade grid it will change and the running total before it.
    GradeBegin { grade: &'a dyn SimGridInterface<f32>, total: f32 },
    /// `ComputeOccupantGrade` finished for `occupant`.
    GradeEnd {
        occupant: &'a dyn OccupantInterface,
        divisor: u32,
        max_value: f32,
        school: bool,
        total: f32,
        grade: &'a dyn SimGridInterface<f32>,
        maps: &'a [Option<Rc<dyn SimGridInterface<f32>>>],
    },
    /// `GetPopulationServed` returned `served` for `occupant` over `tracts` covered tracts.
    PopulationServed {
        occupant: &'a dyn OccupantInterface,
        radius: f32,
        capacity: u32,
        divisor: u32,
        tracts: usize,
        served: u32,
    },
}

/// The observer of the tract developers.
pub type GrowthObserver = Rc<dyn Fn(&TractDeveloper, &GrowthEvent<'_>)>;
/// The observer of the residential simulator.
pub type ResidentialObserver = Rc<dyn Fn(&ResidentialSimulator, &ResidentialEvent<'_>)>;

thread_local! {
    static GROWTH: RefCell<Option<GrowthObserver>> = const { RefCell::new(None) };
    static RESIDENTIAL: RefCell<Option<ResidentialObserver>> = const { RefCell::new(None) };
}

/// Sets (or clears) the observer of every tract developer on this thread.
pub fn set_growth_observer(f: Option<GrowthObserver>) {
    GROWTH.with(|g| *g.borrow_mut() = f);
}

/// Sets (or clears) the observer of the residential simulator on this thread.
pub fn set_residential_observer(f: Option<ResidentialObserver>) {
    RESIDENTIAL.with(|g| *g.borrow_mut() = f);
}

pub(crate) fn growth(dev: &TractDeveloper, event: &GrowthEvent<'_>) {
    if let Some(f) = GROWTH.with(|g| g.borrow().clone()) {
        f(dev, event);
    }
}

pub(crate) fn residential(sim: &ResidentialSimulator, event: &ResidentialEvent<'_>) {
    if let Some(f) = RESIDENTIAL.with(|g| g.borrow().clone()) {
        f(sim, event);
    }
}
