//! This crate's thread-confined globals, gathered in one struct. Each thread that touches one of
//! them gets its own `ThreadState`, the same scope the separate `thread_local!` statics had; every
//! field keeps the `Cell`/`RefCell` and the initial value its static had.
//!
//! The struct lives in a `thread_local!`, so it never crosses threads and needs no `Send`/`Sync`;
//! the per-field `Cell`s are the right tool because every access is a short copy in or out and
//! nothing is ever borrowed across a call.

use crate::audio_event_handler::TorchStatics;
use crate::audio_preferences::AudioModeData;
use std::cell::Cell;
use std::cell::RefCell;

pub(crate) struct ThreadState {
    // audio_aems_event_system
    /// Initialization flag for the sound system.
    pub(crate) sb_initialized: Cell<bool>,
    // audio_ambience_layer
    /// Last x cell seen by the layer; starts at `i32::MAX` as a sentinel.
    pub(crate) s_last_x_cell: Cell<i32>,
    /// Last z cell seen by the layer; starts at `i32::MAX` as a sentinel.
    pub(crate) s_last_z_cell: Cell<i32>,
    /// Last x position seen by the layer; starts at `f32::MAX`.
    pub(crate) sf_last_x: Cell<f32>,
    /// Last z position seen by the layer; starts at `f32::MAX`.
    pub(crate) sf_last_z: Cell<f32>,
    /// Last altitude seen by the layer; starts at 0.0.
    pub(crate) sf_last_altitude: Cell<f32>,
    /// Number of layers that have run `init`. The first init runs the static init; when the count drops back to 0 the static shutdown runs.
    pub(crate) n_static_init: Cell<i32>,
    // audio_ambience_manager
    /// Flag marking the first pass through the attention-rectangle update.
    pub(crate) b_first_time_through: Cell<bool>,
    // audio_event_handler
    pub(crate) torch: Cell<TorchStatics>,
    // audio_listener
    /// Five floats, one per zoom level, holding the listener's zoom distances.
    pub(crate) af_zoom_distances: Cell<[f32; 5]>,
    // audio_preferences
    /// Per-mode audio data, indexed by mode (two entries).
    pub(crate) audio_mode_data: RefCell<[AudioModeData; 2]>,
    /// Set once the dialog has been shown.
    pub(crate) displayed: Cell<bool>,
    /// Set once static initialization has run.
    pub(crate) static_initialized: Cell<bool>,
    /// Minimum music volume, starting at 0.
    pub(crate) min_music_volume: Cell<u32>,
    // audio_scape_manager
    pub(crate) next_handle: Cell<u32>,
    // audio_sound_manager
    /// Counter used by `generate_new_instance_id`.
    pub(crate) instance_id: Cell<u32>,
}

thread_local! {
    pub(crate) static THREAD_STATE: ThreadState = {
        ThreadState {
            sb_initialized: Cell::new(false),
            s_last_x_cell: Cell::new(0x7fff_ffff),
            s_last_z_cell: Cell::new(0x7fff_ffff),
            sf_last_x: Cell::new(f32::MAX),
            sf_last_z: Cell::new(f32::MAX),
            sf_last_altitude: Cell::new(0.0),
            n_static_init: Cell::new(0),
            b_first_time_through: Cell::new(false),
            torch: Cell::new(TorchStatics {
                    last_x: 0, last_y: 0, last_time: 0, mouse_pressed: 0, flared: 0, last_velocity: 0.0,
                }),
            af_zoom_distances: Cell::new([0.0; 5]),
            audio_mode_data: RefCell::new(Default::default()),
            displayed: Cell::new(false),
            static_initialized: Cell::new(false),
            min_music_volume: Cell::new(0),
            next_handle: Cell::new(1),
            instance_id: Cell::new(0),
        }
    };
}

#[cfg(test)]
mod state_tests {
    use super::*;

    #[test]
    fn initial_values_match_the_original_statics() {
        THREAD_STATE.with(|t| {
            assert!(!t.sb_initialized.get());
            assert_eq!((t.s_last_x_cell.get(), t.s_last_z_cell.get()), (i32::MAX, i32::MAX));
            assert_eq!((t.sf_last_x.get(), t.sf_last_z.get()), (f32::MAX, f32::MAX));
            assert_eq!(t.next_handle.get(), 1);
            assert_eq!(t.instance_id.get(), 0);
            assert_eq!(t.af_zoom_distances.get(), [0.0; 5]);
        });
    }

    #[test]
    fn every_thread_gets_its_own_state() {
        THREAD_STATE.with(|t| t.n_static_init.set(5));
        let other = std::thread::spawn(|| THREAD_STATE.with(|t| t.n_static_init.get())).join().unwrap();
        assert_eq!(other, 0);
    }
}
