use crate::framework::{Framework, Service};
use framework::system_service::{SystemService, SystemServiceInterface};
use std::cell::RefCell;

/// App IID (and the app's system service ID).
pub const IID_IGZAPP: u32 = 102;
pub const APP_SERVICE_ID: u32 = 102;
/// `SystemService(102, -2000000)`: the app sits in the `AppInit` band.
pub const APP_SERVICE_PRIORITY: i32 = -2_000_000;

/// The app is also a system service: it is registered in `PreAppInit` and initialised in the `AppInit` band.
/// The methods take `&self`, like [`Service`]. Calls into the app can arrive while one of its own methods is running. For example, `Run` may run the framework loop, which ticks the app, and init and post-framework-init code may ask the app for things again. An app that needs this implements the trait itself with interior mutability. [`AppMut`] in a `RefCell` is the simpler form. It cannot be entered again while one of its calls runs, and it is then skipped as a busy service. This only matters for an app that is re-entered.
pub trait FrameworkApp: Service {
    /// vtable f30: false aborts `sInit` (the COM object is shut down).
    fn pre_framework_init(&self) -> bool {
        true
    }
    /// f38: called after `PostAppInit`; the result is ignored.
    fn post_framework_init(&self) -> bool {
        true
    }
    /// f48 (the Mac framework never calls it: see the shutdown note in `framework`).
    fn pre_framework_shutdown(&self) -> bool {
        true
    }
    /// f40: return true when the app ran its own loop; false makes `sRun` run the
    /// framework loop.
    fn run(&self, _framework: &Framework) -> bool {
        false
    }
    /// Not called from the framework's frame loop.
    fn load_registry(&self) -> bool {
        true
    }
    /// f58, f60, f68. `sInit` calls them in the order services, directors, libraries.
    fn add_dynamic_libraries_here(&self, _framework: &Framework) {}
    fn add_com_directors_here(&self, _framework: &Framework) {}
    fn add_application_services_here(&self, _framework: &Framework) {}
    /// f28.
    fn module_name(&self) -> String;
}

/// The App hooks with `&mut self`, for an app held in a `RefCell` (see
/// [`FrameworkApp`] for what that gives up).
pub trait AppMut: SystemServiceInterface {
    fn pre_framework_init(&mut self) -> bool {
        true
    }
    fn post_framework_init(&mut self) -> bool {
        true
    }
    fn pre_framework_shutdown(&mut self) -> bool {
        true
    }
    fn run(&mut self, _framework: &Framework) -> bool {
        false
    }
    fn load_registry(&mut self) -> bool {
        true
    }
    fn add_dynamic_libraries_here(&mut self, _framework: &Framework) {}
    fn add_com_directors_here(&mut self, _framework: &Framework) {}
    fn add_application_services_here(&mut self, _framework: &Framework) {}
    fn module_name(&self) -> &str;
}

impl<T: AppMut + 'static> FrameworkApp for RefCell<T> {
    framework::delegate! { to self.borrow_mut();
        fn pre_framework_init(&self) -> bool;
        fn post_framework_init(&self) -> bool;
        fn pre_framework_shutdown(&self) -> bool;
        fn run(&self, framework: &Framework) -> bool;
        fn load_registry(&self) -> bool;
        fn add_dynamic_libraries_here(&self, framework: &Framework);
        fn add_com_directors_here(&self, framework: &Framework);
        fn add_application_services_here(&self, framework: &Framework);
    }
    fn module_name(&self) -> String {
        self.borrow().module_name().to_string()
    }
}

/// FrameworkApp's own state: the system service (102, -2000000) and the module name.
pub struct AppBase {
    pub service: SystemService,
    pub module_name: String,
}

impl AppBase {
    pub fn new(module_name: &str) -> Self {
        Self { service: SystemService::new(APP_SERVICE_ID, APP_SERVICE_PRIORITY), module_name: module_name.to_string() }
    }
}
