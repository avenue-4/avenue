use crate::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

/// Service descriptor: (`service_id`, `interface_iid`).
/// Each accessor caches the service pointer it looks up with this descriptor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ServiceDescriptor {
    pub service_id: u32,
    pub iid: u32,
}

pub const SVC_FILE_SYSTEM: ServiceDescriptor = ServiceDescriptor { service_id: 544416093, iid: 3760207456 };
pub const SVC_MESSAGE_SERVER: ServiceDescriptor = ServiceDescriptor { service_id: 1678128007, iid: 3238549282 };
pub const SVC_MESSAGE_SERVER2: ServiceDescriptor = ServiceDescriptor { service_id: 83526747, iid: 1696765127 };
pub const SVC_TEST_SERVICE: ServiceDescriptor = ServiceDescriptor { service_id: 2348147560, iid: 2348147565 };
pub const SVC_REALTIME_DEBUG: ServiceDescriptor = ServiceDescriptor { service_id: 2215944898, iid: 1616159483 };
pub const SVC_GRAPHIC_SYSTEM: ServiceDescriptor = ServiceDescriptor { service_id: 3289776732, iid: 7546940 };
pub const SVC_WIN_MGR: ServiceDescriptor = ServiceDescriptor { service_id: 2752988254, iid: 1444 };
pub const SVC_WIN_CTRL_MGR: ServiceDescriptor = ServiceDescriptor { service_id: 3267554063, iid: 583199519 };
pub const SVC_SOUND_SYSTEM: ServiceDescriptor = ServiceDescriptor { service_id: 600755104, iid: 274757586 };
pub const SVC_SOUND_MGR: ServiceDescriptor = ServiceDescriptor { service_id: 452484091, iid: 989354935 };
pub const SVC_HIT_MAN: ServiceDescriptor = ServiceDescriptor { service_id: 455927409, iid: 3139164584 };
pub const SVC_FONT_SYSTEM: ServiceDescriptor = ServiceDescriptor { service_id: 543635808, iid: 6764896 };
pub const SVC_LANGUAGE_MGR: ServiceDescriptor = ServiceDescriptor { service_id: 1142837360, iid: 5552085 };

/// Trait for objects that can be retrieved through the service locator.
pub trait ServiceObject: Send + Sync + 'static {}

/// Global service locator matching the framework namespace accessor pattern.
/// Original: each `XX()` function lazily queries the framework singleton for
/// a service by (`service_id`, iid) and caches the result in a static pointer.
/// In Rust we model this as a global `HashMap` behind `OnceLock`.
pub struct ServiceLocator {
    services: HashMap<u32, Arc<dyn ServiceObject>>,
    app_dir: PathBuf,
    data_dir: PathBuf,
}

static LOCATOR: OnceLock<ServiceLocator> = OnceLock::new();

impl ServiceLocator {
    pub fn new() -> Self {
        Self { services: HashMap::default(), app_dir: PathBuf::new(), data_dir: PathBuf::new() }
    }

    pub fn register<T: ServiceObject>(&mut self, desc: ServiceDescriptor, service: T) {
        self.services.insert(desc.service_id, Arc::new(service));
    }

    pub fn get(&self, desc: &ServiceDescriptor) -> Option<Arc<dyn ServiceObject>> {
        self.services.get(&desc.service_id).cloned()
    }

    pub fn set_app_dir(&mut self, path: impl Into<PathBuf>) {
        self.app_dir = path.into();
    }

    pub fn set_data_dir(&mut self, path: impl Into<PathBuf>) {
        self.data_dir = path.into();
    }

    pub fn app_dir(&self) -> &PathBuf {
        &self.app_dir
    }

    pub fn data_dir(&self) -> &PathBuf {
        &self.data_dir
    }

    /// Install as the global locator. Can only be called once.
    pub fn install(self) -> bool {
        LOCATOR.set(self).is_ok()
    }
}

impl Default for ServiceLocator {
    fn default() -> Self {
        Self::new()
    }
}

/// `FS()` — get the file system service.
pub fn fs() -> Option<Arc<dyn ServiceObject>> {
    LOCATOR.get()?.get(&SVC_FILE_SYSTEM)
}

/// `MS()` — get the v1 message server.
pub fn ms() -> Option<Arc<dyn ServiceObject>> {
    LOCATOR.get()?.get(&SVC_MESSAGE_SERVER)
}

/// `MS2()` — get the v2 message server.
pub fn ms2() -> Option<Arc<dyn ServiceObject>> {
    LOCATOR.get()?.get(&SVC_MESSAGE_SERVER2)
}

/// `TS()` — get the test service.
pub fn ts() -> Option<Arc<dyn ServiceObject>> {
    LOCATOR.get()?.get(&SVC_TEST_SERVICE)
}

/// `RDD()` — get the realtime debug display.
pub fn rdd() -> Option<Arc<dyn ServiceObject>> {
    LOCATOR.get()?.get(&SVC_REALTIME_DEBUG)
}

/// `GS()` — get the graphic system.
pub fn gs() -> Option<Arc<dyn ServiceObject>> {
    LOCATOR.get()?.get(&SVC_GRAPHIC_SYSTEM)
}

/// `WM()` — get the window manager.
pub fn wm() -> Option<Arc<dyn ServiceObject>> {
    LOCATOR.get()?.get(&SVC_WIN_MGR)
}

/// `WCM()` — get the window control manager.
pub fn wcm() -> Option<Arc<dyn ServiceObject>> {
    LOCATOR.get()?.get(&SVC_WIN_CTRL_MGR)
}

/// `SS()` — get the sound system.
pub fn ss() -> Option<Arc<dyn ServiceObject>> {
    LOCATOR.get()?.get(&SVC_SOUND_SYSTEM)
}

/// `SM()` — get the sound manager.
pub fn sm() -> Option<Arc<dyn ServiceObject>> {
    LOCATOR.get()?.get(&SVC_SOUND_MGR)
}

/// `HM()` — get the hit manager.
pub fn hm() -> Option<Arc<dyn ServiceObject>> {
    LOCATOR.get()?.get(&SVC_HIT_MAN)
}

/// `FO()` — get the font system.
pub fn fo() -> Option<Arc<dyn ServiceObject>> {
    LOCATOR.get()?.get(&SVC_FONT_SYSTEM)
}

/// `LM()` — get the language manager.
pub fn lm() -> Option<Arc<dyn ServiceObject>> {
    LOCATOR.get()?.get(&SVC_LANGUAGE_MGR)
}

/// `ADir()` — get the application directory path.
pub fn app_dir() -> Option<PathBuf> {
    LOCATOR.get().map(|l| l.app_dir.clone())
}

/// `DDir()` — get the data directory path.
pub fn data_dir() -> Option<PathBuf> {
    LOCATOR.get().map(|l| l.data_dir.clone())
}

#[cfg(test)]
mod tests;
