use std::sync::atomic::{AtomicU32, Ordering};

/// IID for SystemServiceInterface the interface lookup.
pub const SYSTEM_SERVICE_IID: u32 = 679458455;

/// Base trait for services registered with the framework.
pub trait SystemServiceInterface {
    fn service_id(&self) -> u32;
    fn set_service_id(&mut self, id: u32);
    fn service_priority(&self) -> i32;
    fn service_tick_priority(&self) -> i32;
    fn is_service_running(&self) -> bool;
    fn set_service_running(&mut self, running: bool);
    fn init(&mut self) -> bool {
        true
    }
    fn shutdown(&mut self) -> bool {
        true
    }
    fn on_idle(&mut self, _elapsed: u32) -> bool {
        true
    }
    fn on_tick(&mut self, _elapsed: u32) -> bool {
        true
    }
}
crate::interface_id!(dyn SystemServiceInterface = crate::message_queue2::IID_IGZSYSTEMSERVICE);

/// Concrete base implementation matching SystemService.
pub struct SystemService {
    service_id: u32,
    service_priority: i32,
    service_tick_priority: i32,
    is_running: bool,
    ref_count: AtomicU32,
}

impl SystemService {
    /// Two-arg constructor: priority == `tick_priority`.
    pub fn new(service_id: u32, priority: i32) -> Self {
        Self {
            service_id,
            service_priority: priority,
            service_tick_priority: priority,
            is_running: false,
            ref_count: AtomicU32::new(0),
        }
    }

    /// Three-arg constructor: separate priority and `tick_priority`.
    pub fn with_tick_priority(service_id: u32, priority: i32, tick_priority: i32) -> Self {
        Self {
            service_id,
            service_priority: priority,
            service_tick_priority: tick_priority,
            is_running: false,
            ref_count: AtomicU32::new(0),
        }
    }

    pub fn add_ref(&self) -> u32 {
        self.ref_count.fetch_add(1, Ordering::Relaxed) + 1
    }

    pub fn release(&self) -> u32 {
        let prev = self.ref_count.fetch_sub(1, Ordering::Relaxed);
        prev - 1
    }

    pub fn ref_count(&self) -> u32 {
        self.ref_count.load(Ordering::Relaxed)
    }
}

impl SystemServiceInterface for SystemService {
    fn service_id(&self) -> u32 {
        self.service_id
    }

    fn set_service_id(&mut self, id: u32) {
        self.service_id = id;
    }

    fn service_priority(&self) -> i32 {
        self.service_priority
    }

    fn service_tick_priority(&self) -> i32 {
        self.service_tick_priority
    }

    fn is_service_running(&self) -> bool {
        self.is_running
    }

    fn set_service_running(&mut self, running: bool) {
        self.is_running = running;
    }
}

#[cfg(test)]
mod tests;
