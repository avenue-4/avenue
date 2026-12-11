//! This crate's thread-confined globals, gathered in one struct. Each thread that touches one of
//! them gets its own `ThreadState`, the same scope the separate `thread_local!` statics had; every
//! field keeps the `Cell`/`RefCell` and the initial value its static had.

use crate::controls::graph::bar::BarGraphSeriesInfo;
use crate::controls::graph::line::LineGraphSeriesInfo;
use crate::controls::graph::pie::PieGraphSeriesInfo;
use crate::controls::graph::scatter::ScatterGraphSeriesInfo;

#[allow(clippy::struct_field_names, reason = "one default series table per graph kind")]
pub(crate) struct ThreadState {
    // controls::graph::bar
    /// Eight default-constructed series infos.
    pub(crate) bar_default_series_info: Vec<BarGraphSeriesInfo>,
    // controls::graph::line
    /// Default info for eight series, each default-constructed. Setting the series count copies entry `i & 7`.
    pub(crate) line_default_series_info: Vec<LineGraphSeriesInfo>,
    // controls::graph::pie
    /// Default series info array: eight default-constructed infos.
    pub(crate) pie_default_series_info: Vec<PieGraphSeriesInfo>,
    // controls::graph::scatter
    /// Default series info array: eight default-constructed series infos.
    pub(crate) scatter_default_series_info: Vec<ScatterGraphSeriesInfo>,
}

thread_local! {
    pub(crate) static THREAD_STATE: ThreadState = {
        ThreadState {
            bar_default_series_info: vec![BarGraphSeriesInfo::default(); 8],
            line_default_series_info: vec![LineGraphSeriesInfo::default(); 8],
            pie_default_series_info: vec![PieGraphSeriesInfo::default(); 8],
            scatter_default_series_info: vec![ScatterGraphSeriesInfo::default(); 8],
        }
    };
}
