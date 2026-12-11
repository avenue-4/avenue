//! Director for the freshness audio module. `GetDirectorID` returns `-44826857`, and the constructor registers its classes through `AddCls` calls.
//! `OnStart` returns true and does nothing else; it has no pre- or post-init or pre-shutdown hooks.
//! It runs as a sub-director of the `Audio` director.

use std::rc::Rc;

use framework::class_registry::COMDllDirector;
use framework::class_registry::ComClass;

use crate::com::{self, Object};
use crate::ids;

use super::cell_player::FreshCellPlayer;
use super::dimension::FreshDimensionPlayer;
use super::player::FreshPlayer;
use super::score::{FreshCell, FreshScore};

/// `cFreshnessCOMDirector::GetDirectorID`.
pub const DIRECTOR_ID: u32 = ids::DIRECTOR_FRESHNESS;

/// The classes this director registers, in registration order.
pub const CLASSES: &[ComClass] = &[
    ComClass { clsid: ids::CLSID_FRESHPLAYER, create: || FreshPlayer::new() as Rc<dyn Object> },
    ComClass { clsid: ids::CLSID_FRESHSCORE, create: || FreshScore::new() as Rc<dyn Object> },
    ComClass { clsid: ids::CLSID_FRESHDIMENSIONPLAYER, create: || FreshDimensionPlayer::new() as Rc<dyn Object> },
    ComClass { clsid: ids::CLSID_FRESHCELL, create: || FreshCell::new() as Rc<dyn Object> },
    ComClass { clsid: ids::CLSID_FRESHCELLPLAYER, create: || FreshCellPlayer::new() as Rc<dyn Object> },
];

/// The director's `AddCls` calls ([`CLASSES`]) in the sound module's registry.
pub fn add_classes() {
    for c in CLASSES {
        com::register_class(c.clsid, c.create);
    }
}

/// The audio director adds this director under the root of the COM framework's director tree at start-up, so the framework's class-object lookup and enumeration find its classes.
pub fn com_director() -> COMDllDirector {
    let mut d = COMDllDirector::new();
    d.add_classes(CLASSES);
    d
}

/// `cFreshnessCOMDirector::OnStart`: returns true.
pub fn on_start() -> bool {
    true
}
