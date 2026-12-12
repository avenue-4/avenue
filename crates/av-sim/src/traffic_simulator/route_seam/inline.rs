//! The inline runner: the trip pass of a bound route provider when no worker thread runs it (a deterministic run, a
//! worker that failed, a session with the worker switched off).
//!
//! It runs the very engine the worker runs, a [`SnapshotWorld`] over a gathered mirror, on the simulation thread, and
//! hands back one source at a time. The trip pass applies each source's chunk whole before it gathers the next one,
//! so the city never holds part of a source and the commit order is the source order, as on the worker. With no
//! provider bound the runner is never used: the in-thread pass searches the live city as it always did.

use super::super::snapshot::{SnapshotWorld, SourceLite, TripChunk, TripPhase};
use super::super::trip_engine::{TripClock, work_on_full_trips, work_on_re_route_trips};

/// The time a search gets, in milliseconds: the worker's slice, so a search never stops for time.
const SLICE_MS: i32 = 10_000;

/// The clock of an inline search: time is never up inside a source. The pass yields only between sources.
struct WholeSource;

impl TripClock for WholeSource {
    fn time_up(&mut self) -> bool {
        false
    }

    fn remaining_ms(&mut self) -> i32 {
        SLICE_MS
    }
}

/// The inline pass between two work calls: the world its sources are searched over. The world exists from the end of
/// the pass's gather on.
#[derive(Debug, Default)]
pub(crate) struct InlinePass {
    pub(crate) world: Option<Box<SnapshotWorld>>,
}

/// Runs the trip engine of `world`'s phase over `source` to its end and returns the source's chunk (`None` when the
/// engine finished no source, which a staged source never does).
pub(crate) fn search_source(world: &mut SnapshotWorld, source: SourceLite) -> Option<TripChunk> {
    world.load_source(source);
    let mut clock = WholeSource;
    loop {
        let done = match world.phase {
            TripPhase::ReRoute => work_on_re_route_trips(world, &mut clock),
            TripPhase::Full => work_on_full_trips(world, &mut clock),
        };
        if done {
            return world.flush_chunk();
        }
    }
}
