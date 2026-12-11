//! COM director for the sound subsystem.
//! - `AddCls`: registers the sound system, sound manager, segment data source creator, property cache, default event handler, and instance cache.
//! - `OnStart`: creates the sound system and sound manager and adds them as system services, then creates the default event handler and registers it with the sound system.
//! - `PostAppInit`: adds the global instance (-869264146) to the property cache.
//! - `PreAppShutdown`: disables sound updates. It does not shut the sound system down.

use std::rc::Rc;

use framework::class_registry::COMDllDirector;
use framework::class_registry::ComClass;

use crate::com::{self, Object};
use crate::gzsound::datasource::creator::SndSegmentDataSourceCreator;
use crate::gzsound::default_event_handler::SndDefaultEventHandler;
use crate::gzsound::instance_cache::SndInstanceCache;
use crate::gzsound::mgr::SndMgrImpl;
use crate::gzsound::property_cache::SndPropertyCache;
use crate::gzsound::sys::SndSys;
use crate::ids;
use crate::interfaces::{SndDataSourceCreator, SndEventHandler};

/// Returns this director's ID.
pub const DIRECTOR_ID: u32 = ids::DIRECTOR_GZSOUND;

/// The `AddCls` calls made when the director is constructed, in order.
pub const CLASSES: &[ComClass] = &[
    ComClass { clsid: ids::CLSID_GZSNDSYS, create: || SndSys::new() as Rc<dyn Object> },
    ComClass { clsid: ids::CLSID_GZSNDMGR, create: || SndMgrImpl::new() as Rc<dyn Object> },
    ComClass {
        clsid: ids::CLSID_GZSNDSEGMENTDATASOURCECREATOR,
        create: || SndSegmentDataSourceCreator::new() as Rc<dyn Object>,
    },
    ComClass { clsid: ids::CLSID_GZSNDPROPERTYCACHE, create: || SndPropertyCache::new() as Rc<dyn Object> },
    ComClass { clsid: ids::CLSID_GZSNDDEFAULTEVENTHANDLER, create: || SndDefaultEventHandler::new() as Rc<dyn Object> },
    ComClass { clsid: ids::CLSID_GZSNDINSTANCECACHE, create: || SndInstanceCache::new() as Rc<dyn Object> },
];

/// The director's `AddCls` calls ([`CLASSES`]) in the sound module's registry.
pub fn add_classes() {
    for c in CLASSES {
        com::register_class(c.clsid, c.create);
    }
    com::register::<dyn SndDataSourceCreator>(ids::CLSID_GZSNDSEGMENTDATASOURCECREATOR, || {
        SndSegmentDataSourceCreator::new() as Rc<dyn SndDataSourceCreator>
    });
}

/// The audio director adds this director under the root of the director tree at startup, so its classes are served by the COM class lookup and enumeration.
pub fn com_director() -> COMDllDirector {
    let mut d = COMDllDirector::new();
    d.add_classes(CLASSES);
    d
}

/// Startup hook for the sound director.
pub fn on_start() -> bool {
    com::add_service(ids::SERVICE_GZSNDSYS, SndSys::new());
    com::add_service(ids::SERVICE_GZSNDMGR, SndMgrImpl::new());
    let handler: Rc<dyn SndEventHandler> = SndDefaultEventHandler::new();
    if let Some(sys) = com::snd_sys() {
        sys.register_event_handler(handler);
    }
    true
}

/// Post-app-init hook for the sound director.
pub fn post_app_init() -> bool {
    let Some(sys) = com::snd_sys() else { return false };
    if let Some(pc) = sys.get_snd_property_cache() {
        pc.add_instance(ids::INSTANCE_PROPERTYCACHE_GLOBAL);
    }
    true
}

/// Pre-shutdown hook: disables sound updates.
pub fn pre_app_shutdown() -> bool {
    if let Some(sys) = com::snd_sys() {
        sys.disable_updates();
    }
    true
}
