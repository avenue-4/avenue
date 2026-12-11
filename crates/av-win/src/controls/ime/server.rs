//! The system service between the platform input method and the IME windows, registered as service 717509703 with priority -999999.
//! It owns the composition string data and the candidate list data and, on Win32, would talk to the IMM. On the Mac every such function is a stub (see the module docs of `ime`), which here is the [`NoIme`] platform.

use framework::message2::MessageServer2Interface;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use framework::system_service::{SystemService, SystemServiceInterface};

use super::data::{IMECandidateListData, IMECandidateListDataEx, IMECompositionStringData, IMECompositionStringDataEx};
use super::{IMEPlatform, NoIme, PRIORITY_IME_SERVER, SERVICE_IME_SERVER, ms2_service};
use crate::rz::MessageServer;
use crate::services;

/// The primary interface of the IME server
/// (after the interface lookup and the reference count; the two destructors come last).
pub trait WinIMEServerInterface {
    /// Initializes the IME server.
    fn init(&self) -> bool;
    /// Shuts the IME server down.
    fn shutdown(&self) -> bool;
    /// Reports whether an IME is available.
    fn is_ime_available(&self) -> bool;
    /// Returns whether the IME is enabled.
    fn get_enabled(&self) -> bool;
    /// Sets whether the IME is enabled.
    fn set_enabled(&self, on: bool);
    /// Returns whether composition is enabled.
    fn get_composition_enabled(&self) -> bool;
    /// Sets whether composition is enabled.
    fn set_composition_enabled(&self, on: bool) -> bool;
    /// Returns whether composition is active.
    fn get_composition_active(&self) -> bool;
    /// Sets whether composition is active.
    fn set_composition_active(&self, on: bool) -> bool;
    /// Returns the composition string data: the value held by the server at
    fn get_composition_string_data(&self) -> Rc<RefCell<IMECompositionStringData>>;
    /// Sets the composition string from a buffer of 16-bit code units and its length.
    fn set_composition_string(&self, s: Option<&[u16]>, len: u32) -> bool;
    /// Returns whether the candidate list is active.
    fn get_candidate_list_active(&self) -> bool;
    /// Sets whether the candidate list is active.
    fn set_candidate_list_active(&self, on: bool) -> bool;
    /// Returns the candidate list data.
    fn get_candidate_list_data(&self) -> Rc<RefCell<IMECandidateListData>>;
    /// Sets the selected index in the candidate list.
    fn set_candidate_list_selection(&self, index: u32) -> bool;
}
framework::interface_id!(dyn WinIMEServerInterface = crate::controls::ime::IID_IGZWINIMESERVER);

/// WinIMEServer.
pub struct WinIMEServer {
    system_service: RefCell<SystemService>,
    /// The service id is also kept beside the reference count. Nothing reads it.
    service_id_copy: u32,
    initialized: Cell<bool>,
    /// Whether the input method editor is on. Starts as true, set in the constructor.
    enabled: Cell<bool>,
    /// The message server, taken from the global message service by init.
    message_server: RefCell<Option<Rc<MessageServer>>>,
    /// The second message server, taken from the global message service by init.
    message_server2: RefCell<Option<Rc<dyn MessageServer2Interface>>>,
    composition: IMECompositionStringDataEx,
    candidates: IMECandidateListDataEx,
    /// The input-method side (the Mac build: [`NoIme`]).
    platform: RefCell<Rc<dyn IMEPlatform>>,
}

impl WinIMEServer {
    /// Creates the service with id 717509703 and priority -999999, reference count 0, not initialised, enabled, no services, and fresh composition and candidate list data. This is the Mac platform.
    pub fn new() -> Rc<WinIMEServer> {
        Self::with_platform(Rc::new(NoIme))
    }

    /// The same object over another input-method platform.
    pub fn with_platform(platform: Rc<dyn IMEPlatform>) -> Rc<WinIMEServer> {
        Rc::new(WinIMEServer {
            system_service: RefCell::new(SystemService::new(SERVICE_IME_SERVER, PRIORITY_IME_SERVER)),
            service_id_copy: SERVICE_IME_SERVER,
            initialized: Cell::new(false),
            enabled: Cell::new(true),
            message_server: RefCell::new(None),
            message_server2: RefCell::new(None),
            composition: IMECompositionStringDataEx::new(),
            candidates: IMECandidateListDataEx::new(),
            platform: RefCell::new(platform),
        })
    }

    /// Replaces the input-method platform.
    pub fn set_platform(&self, platform: Rc<dyn IMEPlatform>) {
        *self.platform.borrow_mut() = platform;
    }

    pub fn platform(&self) -> Rc<dyn IMEPlatform> {
        self.platform.borrow().clone()
    }

    /// The system service part of this struct: service 717509703, priority
    /// -999999.
    pub fn service_id(&self) -> u32 {
        self.system_service.borrow().service_id()
    }
    pub fn service_priority(&self) -> i32 {
        self.system_service.borrow().service_priority()
    }
    pub fn service_id_copy(&self) -> u32 {
        self.service_id_copy
    }
    pub fn is_initialized(&self) -> bool {
        self.initialized.get()
    }
    pub fn message_server(&self) -> Option<Rc<MessageServer>> {
        self.message_server.borrow().clone()
    }
    pub fn message_server2(&self) -> Option<Rc<dyn MessageServer2Interface>> {
        self.message_server2.borrow().clone()
    }
    /// The extended composition string data.
    pub fn composition_data_ex(&self) -> &IMECompositionStringDataEx {
        &self.composition
    }
    /// The extended candidate list data.
    pub fn candidate_list_data_ex(&self) -> &IMECandidateListDataEx {
        &self.candidates
    }
}

impl WinIMEServerInterface for WinIMEServer {
    /// Initialises the server once. Takes the shared system handles (`MS()` and `MS2()`), each replaced only when it differs. When enabled, sets enabled to false and then calls `set_enabled(true)`. Returns true.
    fn init(&self) -> bool {
        if self.initialized.get() {
            return true;
        }
        self.initialized.set(true);
        let ms = services::ms();
        let same = match (&*self.message_server.borrow(), &ms) {
            (Some(a), Some(b)) => Rc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        if !same {
            let old = std::mem::replace(&mut *self.message_server.borrow_mut(), ms);
            drop(old);
        }
        let ms2 = ms2_service();
        let same = match (&*self.message_server2.borrow(), &ms2) {
            (Some(a), Some(b)) => std::ptr::addr_eq(Rc::as_ptr(a), Rc::as_ptr(b)),
            (None, None) => true,
            _ => false,
        };
        if !same {
            let old = std::mem::replace(&mut *self.message_server2.borrow_mut(), ms2);
            drop(old);
        }
        if self.enabled.get() {
            self.enabled.set(false);
            WinIMEServerInterface::set_enabled(self, true);
        }
        true
    }

    /// Shuts the server down once it is initialised. Releases both handles, then calls `set_enabled(false)`. Returns true.
    fn shutdown(&self) -> bool {
        if !self.initialized.get() {
            return true;
        }
        self.initialized.set(false);
        let ms = self.message_server.borrow_mut().take();
        drop(ms);
        let ms2 = self.message_server2.borrow_mut().take();
        drop(ms2);
        WinIMEServerInterface::set_enabled(self, false);
        true
    }

    /// Reports whether the platform IME is available (Mac: false).
    fn is_ime_available(&self) -> bool {
        self.platform().is_ime_available()
    }

    /// Returns the enabled flag.
    fn get_enabled(&self) -> bool {
        self.enabled.get()
    }

    /// When the value changes, stores the new flag, then notifies the platform (Mac: nothing).
    fn set_enabled(&self, on: bool) {
        if self.enabled.get() == on {
            return;
        }
        self.enabled.set(on);
        self.platform().set_enabled(on);
    }

    framework::delegate! { to self.platform();
        /// Reports the platform's composition-enabled state (Mac: true).
        fn get_composition_enabled(&self) -> bool;
        /// Sets the platform's composition-enabled state (Mac: true).
        fn set_composition_enabled(&self, on: bool) -> bool;
    }

    /// Returns the active flag of the composition data.
    fn get_composition_active(&self) -> bool {
        self.composition.active()
    }

    /// Reads the current state through the overridable `get_composition_active`, then applies the change to the platform (Mac: true).
    fn set_composition_active(&self, on: bool) -> bool {
        let was = WinIMEServerInterface::get_composition_active(self);
        self.platform().set_composition_active(on, was)
    }

    /// Returns the composition string data.
    fn get_composition_string_data(&self) -> Rc<RefCell<IMECompositionStringData>> {
        self.composition.data()
    }

    /// Stores a copy of the first `len` units of `s` as the composition string. A null `s` or a `len` of 0 gives an empty string.
    /// The data's set routine is not called, so the public part keeps what the last set made. Returns true.
    fn set_composition_string(&self, s: Option<&[u16]>, len: u32) -> bool {
        let mut tmp: Vec<u16> = Vec::new();
        if let Some(s) = s
            && len != 0
        {
            tmp = (0..len as usize).map(|i| s.get(i).copied().unwrap_or(0)).collect();
        }
        self.composition.assign_string(&tmp);
        true
    }

    /// Returns the active flag of the candidate list data.
    fn get_candidate_list_active(&self) -> bool {
        self.candidates.active()
    }

    /// Reads the current state through `get_candidate_list_active`, then applies the change to the platform (Mac: true).
    fn set_candidate_list_active(&self, on: bool) -> bool {
        let was = WinIMEServerInterface::get_candidate_list_active(self);
        self.platform().set_candidate_list_active(on, was)
    }

    /// Returns the candidate list data.
    fn get_candidate_list_data(&self) -> Rc<RefCell<IMECandidateListData>> {
        self.candidates.data()
    }

    /// Selects a candidate by index, passing the platform the number of candidate strings. On the Mac, succeeds when `index < count`.
    fn set_candidate_list_selection(&self, index: u32) -> bool {
        self.platform().set_candidate_list_selection(index, self.candidates.string_count())
    }
}

impl Drop for WinIMEServer {
    /// When the last reference is released, runs `shutdown`, then releases the remaining owned data.
    fn drop(&mut self) {
        WinIMEServerInterface::shutdown(self);
    }
}

/// Returns this server for IIDs 1 and 717507303. Other IIDs go to the system service query, which answers 679458455 with the service itself and passes the rest to the base unknown query.
impl framework::Object for WinIMEServer {
    framework::interfaces! { WinIMEServer {
        dyn framework::Object,
        dyn WinIMEServerInterface,
        // Answers the system service interface id without a typed face. The port's service slots are `av_base::Service`, which has no IID type of its own.
        id crate::ids::IID_IGZSYSTEMSERVICE => |_o| None::<framework::DynObj>,
    } }
}
