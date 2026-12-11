//! This crate's thread-confined globals, gathered in one struct. Each thread that touches one of
//! them gets its own `ThreadState`, the same scope the separate `thread_local!` statics had; every
//! field keeps the `Cell`/`RefCell` and the initial value its static had.

use crate::disaster_riot::DisasterManagerRiot;
use crate::disaster_toxic::DisasterInstanceToxic;
use crate::fire_occupant::FireOccupant;
use av_lib::response_curve::ResponseCurve;
use std::cell::Cell;
use std::cell::RefCell;

pub(crate) struct ThreadState {
    // disaster_earthquake
    /// Whether the typical fault-line slope has been drawn.
    pub(crate) sb_fault_line_slope_inited: Cell<bool>,
    /// Cached typical fault-line slope, in radians.
    pub(crate) s_fault_line_slope: Cell<f32>,
    /// Microseconds between shake effects: 10000.
    pub(crate) k_micro_secs_between_shake_effects: Cell<u32>,
    // disaster_riot
    /// The riot managers this crate created, kept typed next to the interface handle the layer hands out.
    pub(crate) riot_managers: av_iface::concrete_slot::ConcreteSlot<DisasterManagerRiot>,
    // disaster_toxic
    /// The toxic instances this crate created, kept typed next to the interface handle the manager lists.
    pub(crate) toxic_instances: av_iface::concrete_slot::ConcreteSlot<DisasterInstanceToxic>,
    // disaster_volcano
    /// Production-rate curve, heap-allocated. `None` means no curve has been created.
    pub(crate) production_rate_curve: RefCell<Option<ResponseCurve>>,
    /// Solidification-rate curve. `None` until created.
    pub(crate) solidification_rate_curve: RefCell<Option<ResponseCurve>>,
    /// Scale applied to lava production intensity. Defaults to 1.0.
    pub(crate) scale_intensity_of_production: Cell<f32>,
    /// Total duration of the lava flow in seconds. Defaults to 20.0.
    pub(crate) total_lava_time_in_secs: Cell<f32>,
    /// Radius of the lava orifice. Defaults to 100.
    pub(crate) lava_orifice_radius: Cell<u32>,
    // fire_occupant
    /// The fire occupants this crate created, kept typed next to the interface handle the occupant manager lists.
    pub(crate) fire_occupants: av_iface::concrete_slot::ConcreteSlot<FireOccupant>,
}

thread_local! {
    pub(crate) static THREAD_STATE: ThreadState = const {
        ThreadState {
            sb_fault_line_slope_inited: Cell::new(false),
            s_fault_line_slope: Cell::new(0.0),
            k_micro_secs_between_shake_effects: Cell::new(10000),
            riot_managers: av_iface::concrete_slot::ConcreteSlot::new(),
            toxic_instances: av_iface::concrete_slot::ConcreteSlot::new(),
            production_rate_curve: RefCell::new(None),
            solidification_rate_curve: RefCell::new(None),
            scale_intensity_of_production: Cell::new(1.0),
            total_lava_time_in_secs: Cell::new(20.0),
            lava_orifice_radius: Cell::new(100),
            fire_occupants: av_iface::concrete_slot::ConcreteSlot::new(),
        }
    };
}
