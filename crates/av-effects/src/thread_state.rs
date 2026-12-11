//! This crate's thread-confined globals, gathered in one struct. Each thread that touches one of
//! them gets its own `ThreadState`, the same scope the separate `thread_local!` statics had; every
//! field keeps the `Cell`/`RefCell` and the initial value its static had.

use crate::effects_manager::EffectsManager;
use crate::effects_resource::EffectsResource;
use framework::random::Random;
use framework::string::EngineString;
use std::cell::RefCell;

pub(crate) struct ThreadState {
    // attractor_effect
    /// Static read buffer for string stream reads. It survives between reads, so a failed read leaves the previous string in place.
    pub(crate) attractor_effect_in_string: RefCell<EngineString>,
    // brush_effect
    /// The random generator of the brush effect. `None` until [`static_init`].
    pub(crate) brush_effect_m_random: RefCell<Option<Random>>,
    // decal_effect
    /// The shared RNG used for decal variance. `None` until [`static_init`].
    pub(crate) decal_effect_m_random: RefCell<Option<Random>>,
    // dynamic_particle_effect
    /// Shared random generator for particle effects. `None` until [`static_init`].
    pub(crate) dynamic_particle_effect_m_random: RefCell<Option<Random>>,
    // effects_manager
    /// The effects managers this crate created, kept typed next to the interfaces they are handed out as.
    pub(crate) managers: av_iface::concrete_slot::ConcreteSlot<EffectsManager>,
    // effects_resource
    /// The effects resources this crate created, kept typed next to the interfaces they are handed out as.
    pub(crate) resources: av_iface::concrete_slot::ConcreteSlot<EffectsResource>,
    // misc_effect_definitions
    /// `IN_STRING` is a shared string buffer used by the string reader, with one guard covering both record readers.
    /// If a read fails, the buffer keeps its previous text, which the record then copies.
    pub(crate) misc_effect_definitions_in_string: RefCell<EngineString>,
    // sequence_effect
    /// Shared string buffer for reading item names. It persists between calls, so a failed read leaves the previous value in place.
    pub(crate) sequence_effect_in_string: RefCell<EngineString>,
}

thread_local! {
    pub(crate) static THREAD_STATE: ThreadState = {
        ThreadState {
            attractor_effect_in_string: RefCell::new(EngineString::from_str("")),
            brush_effect_m_random: RefCell::new(None),
            decal_effect_m_random: RefCell::new(None),
            dynamic_particle_effect_m_random: RefCell::new(None),
            managers: av_iface::concrete_slot::ConcreteSlot::new(),
            resources: av_iface::concrete_slot::ConcreteSlot::new(),
            misc_effect_definitions_in_string: RefCell::new(EngineString::new()),
            sequence_effect_in_string: RefCell::new(EngineString::new()),
        }
    };
}
