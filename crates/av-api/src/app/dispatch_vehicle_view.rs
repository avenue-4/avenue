//! The dispatch vehicle view as seen by the lower crates: this type's own methods, none of which belong to an interface. It is the view the dispatch manager returns.

use crate::*;
use std::rc::Rc;

/// Tracker kind for indicators. Its variants are unnamed; callers pass 3 (the city situation manager), 4 (show-all-indicators, used by the city situation manager and player-drive input), and 6.
#[repr(transparent)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct DispatchVehicleView_TrackerType(pub u32);

/// DispatchVehicleView as `Automata` uses it (the city situation manager and the player
/// drive control hold a pointer to it). None of these functions is a slot of an interface.
#[av_derive::fakeable]
pub trait DispatchVehicleViewInterface {
    /// Flashes the indicator for `handle`; `flash` turns flashing on or off and `duration` sets how long.
    fn flash_indicator(&self, handle: u32, flash: bool, duration: f32);
    /// Shows or hides all indicators of the given tracker kind.
    fn show_all_indicators(&self, tracker: DispatchVehicleView_TrackerType, show: bool);
    /// Sets the maximum value for indicators of the given tracker kind.
    fn set_indicator_max(&self, tracker: DispatchVehicleView_TrackerType, max: u32);
    /// Returns the handle, or 0 on failure. The name may be null.
    fn track_occupant(
        &self,
        occupant: Option<&Rc<dyn OccupantInterface>>,
        tracker: DispatchVehicleView_TrackerType,
        id: u32,
        name: Option<&EngineString>,
    ) -> u32;
    /// Returns a plain bool: only the low byte of the result is set.
    fn untrack_occupant(&self, handle: u32, remove_from_city: bool) -> bool;
    /// Returns a copy of the tracker's last screen icon rect, or `None` if the handle is unknown or the rect is empty. The sole caller reads it, so a copy is returned.
    fn get_last_screen_icon_rect(&self, handle: u32) -> Option<IntRect>;
    /// Not a method of the view: the input handling inlines this walk. Finds the first track entry with `key` (lower bound in the track map) and sets the 0x400 flag on its track info, if one exists.
    fn mark_first_track_of_key(&self, key: u8);
}
