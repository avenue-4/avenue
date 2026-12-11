//! This exists only in Avenue (it has no counterpart in the original game): the zoom change's
//! sub-phase timers for the frame log
//! (`AVENUE_FRAME_LOG`). Each [`Bucket`] sums the time of its spans on the game thread; the
//! first frame drawn after a zoom change (`ViewChanged`, [`mark`]) prints and resets them as one
//! `zoom-breakdown` line. Inert (one `OnceLock` read) when the log is off.

use framework::cast::*;
use std::cell::Cell;
use std::fmt::Write as _;
use std::time::Instant;

/// The timed sub-phases of one zoom change.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(usize)]
pub enum Bucket {
    /// The whole `PostViewZoom` send (every listener).
    PostViewZoom,
    /// The model maker's `PostViewZoom` (`DoZoomAndRotationChange`, dry cut included).
    ModelMaker,
    /// The renderer's `PostViewZoom`.
    Render,
    /// The dry cut's spiral (`ThreadFunction` runs).
    Spiral,
    /// The dry cut's off-screen deferral.
    Defer,
    /// The dry cut's pre-commit preparation (`port_prepare_cell`).
    Prepare,
    /// The staging commit (`ProcessLoadedCells` of the screen).
    Commit,
    /// `GetOccupantsByStandardCityCells` inside the commit.
    OmQuery,
    /// The model id lookups of `LoadOccupantModelsForZoomAndRotation`.
    IdLookup,
    /// `port_park_models` + `RemoveModels`.
    Remove,
    /// `AddModels` (shadows included).
    Add,
    /// `CreateOccupantShadow` inside `AddModels`.
    Shadow,
    /// The frame's static view (`DrawStaticView` and its view object lists).
    DrawStatic,
    /// The change queue of the frame (`ProcessModelChangeQueue`).
    ChangeQueue,
    /// The static view's phase 0 object list (terrain).
    Phase0,
    /// `DrawStaticView`.
    StaticView,
    /// The static view's phase 2 object list.
    Phase2,
}

const N: usize = 17;
const NAMES: [&str; N] = [
    "post_view_zoom",
    "model_maker",
    "render",
    "spiral",
    "defer",
    "prepare",
    "commit",
    "om_query",
    "id_lookup",
    "remove",
    "add",
    "shadow",
    "draw_static",
    "change_queue",
    "phase0",
    "static_view",
    "phase2",
];

thread_local! {
    static NS: [Cell<u64>; N] = const { [const { Cell::new(0) }; N] };
    static CALLS: [Cell<u64>; N] = const { [const { Cell::new(0) }; N] };
}

/// A running span; adds its time to its bucket when dropped.
pub struct Span(Option<(Bucket, Instant)>);

/// Starts timing `b`; inert unless `framework::perf::enabled()`.
#[must_use = "the span measures until it is dropped"]
pub fn span(b: Bucket) -> Span {
    Span(framework::perf::enabled().then(|| (b, Instant::now())))
}

impl Drop for Span {
    fn drop(&mut self) {
        if let Some((b, t0)) = self.0 {
            let ns = u64::try_from(t0.elapsed().as_nanos()).unwrap_or(u64::MAX);
            NS.with(|a| a[b as usize].set(a[b as usize].get() + ns));
            CALLS.with(|a| a[b as usize].set(a[b as usize].get() + 1));
        }
    }
}

thread_local! {
    static MARK: Cell<Option<i32>> = const { Cell::new(None) };
}

/// Notes that a zoom change to `zoom` started: the next drawn frame prints the breakdown.
pub fn mark(zoom: i32) {
    if framework::perf::enabled() {
        MARK.with(|m| m.set(Some(zoom)));
    }
}

/// After a drawn frame: prints the breakdown of the zoom [`mark`]ed since the last one.
pub fn flush_marked() {
    if let Some(z) = MARK.with(Cell::take) {
        flush(&format!("z={z}"));
    }
}

/// Prints the non-empty buckets as one `zoom-breakdown` line (`label` first) and resets them.
pub fn flush(label: &str) {
    if !framework::perf::enabled() {
        return;
    }
    let mut out = String::new();
    NS.with(|ns| {
        CALLS.with(|calls| {
            for i in 0..N {
                let (t, c) = (ns[i].replace(0), calls[i].replace(0));
                if c != 0 {
                    let _ = write!(out, " {}={:.1}ms/{}", NAMES[i], t.to_f64_lossy() / 1e6, c);
                }
            }
        });
    });
    if !out.is_empty() {
        eprintln!("avenue: zoom-breakdown [{label}]{out}");
    }
}
