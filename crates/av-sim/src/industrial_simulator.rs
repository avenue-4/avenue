//! An agent with no work: Init and Shutdown only flip the active flag, and Write and Read carry only the version (1).

use std::cell::Cell;
use std::rc::Rc;

use av_iface::*;
use framework::message2::{Message2 as Msg2, MessageRef, MessageTarget2Interface};

/// The interface lookup compare for the message target 2 interface (`IID_IGZ_MESSAGE_TARGET2`).
pub const IID_IGZ_MESSAGE_TARGET2: u32 = 0x4522_94aa;
/// The interface lookup compare for the serializable interface (`IID_IGZ_SERIALIZABLE`).
pub const IID_IGZ_SERIALIZABLE: u32 = 0xe4fd_a3d4;
/// Object.
pub const IID_IGZUNKNOWN: u32 = 0x0000_0001;
/// Class identifier of the industrial simulator.
pub const INDUSTRIAL_SIMULATOR_CLSID: u32 = 0xa990_c022;

thread_local! {
    /// Records whether static initialisation has run.
    pub static STATIC_INITIALIZED: Cell<bool> = const { Cell::new(false) };
}

pub struct IndustrialSimulator {
    pub initialized: Cell<bool>,
    /// The count of outstanding references to the simulator.
    pub ref_count: framework::refcount::RefCount,
}

impl IndustrialSimulator {
    /// Zeroed object (the constructor is the COM director's, another sheet).
    pub fn new() -> Rc<Self> {
        Rc::new(Self { initialized: Cell::new(false), ref_count: framework::refcount::RefCount::new(0) })
    }

    /// The first call sets the active flag and the static-initialised flag. Always returns `true`.
    pub fn init(&self) -> bool {
        if self.initialized.get() {
            return true;
        }
        self.initialized.set(true);
        STATIC_INITIALIZED.with(|s| {
            if !s.get() {
                s.set(true);
            }
        });
        true
    }

    /// Clears the active flag. Always returns `true`.
    pub fn shutdown(&self) -> bool {
        if !self.initialized.get() {
            return true;
        }
        self.initialized.set(false);
        true
    }

    /// Writes the version value `1` as a u16, and returns success when the stream reports no error.
    pub fn write(&self, s: &dyn OStream) -> bool {
        s.set_uint16(1);
        !s.get_error()
    }

    /// Reads a u16 and succeeds only if it equals `1`. A failed read counts as `0`, so it returns false.
    pub fn read(&self, s: &dyn IStream) -> bool {
        let mut v = 0u16;
        s.get_uint16(&mut v);
        if v != 1 {
            return false;
        }
        !s.get_error()
    }

    /// Reads the message type and returns `true`.
    pub fn do_message_impl(&self, msg: &dyn Msg2) -> bool {
        msg.get_type();
        true
    }
}

// Nothing beyond the interface tables needs tearing down.

impl Object for IndustrialSimulator {
    // Interface lookup checks the requested IDs in comparison order. AddRef increments the reference count. Release decrements the count when it is at least 2 and returns the new count. Otherwise it calls shutdown, destroys the object, and returns 0.
    framework::interfaces! { IndustrialSimulator [ref_count => IndustrialSimulatorInterface::shutdown] {
        dyn Serializable,
        dyn Object,
        dyn MessageTarget2Interface,
        dyn IndustrialSimulatorInterface,
    } }
}

impl IndustrialSimulatorInterface for IndustrialSimulator {
    fn init(&self) -> bool {
        IndustrialSimulator::init(self)
    }
    fn shutdown(&self) -> bool {
        IndustrialSimulator::shutdown(self)
    }
    fn write(&self, ostream: &dyn OStream) -> bool {
        IndustrialSimulator::write(self, ostream)
    }
    fn read(&self, istream: &dyn IStream) -> bool {
        IndustrialSimulator::read(self, istream)
    }
    /// Returns the class ID `0xa990c022`.
    fn get_gzclsid(&self) -> i32 {
        INDUSTRIAL_SIMULATOR_CLSID.cast_signed()
    }
    fn do_message(&self, message: Option<&Rc<dyn Message2>>) -> bool {
        if let Some(m) = message {
            m.get_type();
        }
        true
    }
}

impl Serializable for IndustrialSimulator {
    fn write(&self, ostream: &dyn OStream) -> bool {
        IndustrialSimulator::write(self, ostream)
    }
    fn read(&self, istream: &dyn IStream) -> bool {
        IndustrialSimulator::read(self, istream)
    }
    framework::gzclsid! {
        return INDUSTRIAL_SIMULATOR_CLSID
    }
}

impl framework::message2::MessageTarget2Interface for IndustrialSimulator {
    fn do_message(&self, msg: &MessageRef) -> bool {
        self.do_message_impl(&**msg)
    }
}
