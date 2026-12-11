//! Registers the sound, 3D sound and Mac sound-system classes with the director. On start, it creates the Mac sound system and adds it as a system service, identified by the system-service interface ID.

use std::rc::Rc;

use framework::class_registry::COMDllDirector;
use framework::class_registry::ComClass;

use crate::com::{self, Object};
use crate::ids;
use crate::interfaces::SndInterface;
use crate::mac::snd::Snd;
use crate::mac::sys_mac::SndSysMac;

/// `SndSysMacCOMDirector::GetDirectorID`.
pub const DIRECTOR_ID: u32 = ids::DIRECTOR_GZSNDSYSMAC;
/// The `AddCls` calls made by the director's constructor, in order.
pub const CLASSES: &[ComClass] = &[
    ComClass { clsid: ids::CLSID_GZSND, create: || Snd::new() as Rc<dyn Object> },
    ComClass { clsid: ids::CLSID_GZSND3D, create: || Snd::new_3d() as Rc<dyn Object> },
    ComClass { clsid: ids::CLSID_GZSNDSYSMAC, create: || SndSysMac::new() as Rc<dyn Object> },
];

/// The director's `AddCls` calls ([`CLASSES`]) in the sound module's registry.
pub fn add_classes() {
    for c in CLASSES {
        com::register_class(c.clsid, c.create);
    }
    com::register::<dyn SndInterface>(ids::CLSID_GZSND, || Snd::new() as Rc<dyn SndInterface>);
    com::register::<dyn SndInterface>(ids::CLSID_GZSND3D, || Snd::new_3d() as Rc<dyn SndInterface>);
}

/// Attached under the root of the COM director tree during startup, so its classes are visible to the framework's class lookup and enumeration.
pub fn com_director() -> COMDllDirector {
    let mut d = COMDllDirector::new();
    d.add_classes(CLASSES);
    d
}

pub fn on_start() -> bool {
    com::add_service(ids::SERVICE_GZSNDSYSMAC, SndSysMac::new());
    true
}
