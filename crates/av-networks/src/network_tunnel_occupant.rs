//! The tunnel mouth: an occupant with a pre-built model that holds the other mouth.

use std::cell::RefCell;
use std::rc::Rc;

use av_iface::*;

use crate::network_occupant_with_pre_built_model::{NetworkOccupantBase, NetworkOccupantWithPreBuiltModel};

/// Const accessor returning the tunnel occupant's class ID.
pub const CLSID_TUNNEL_OCCUPANT: u32 = 0x8a4b_d52b;

/// NetworkTunnelOccupant (sizeof 0x238).
#[derive(Default)]
pub struct NetworkTunnelOccupant {
    pub base: NetworkOccupantWithPreBuiltModel,
    /// The other mouth of the tunnel (held through a counted reference).
    pub other_end_occupant: RefCell<Option<Rc<dyn NetworkOccupantInterface>>>,
}

/// Teardown releases the other mouth without zeroing its field, then drops the base occupant, in that order.
impl Drop for NetworkTunnelOccupant {
    fn drop(&mut self) {
        let other = self.other_end_occupant.get_mut().take();
        drop(other);
    }
}

impl NetworkTunnelOccupant {
    /// Object memory comes from a fixed-size block allocator. Here the memory belongs to the owner's `Rc`.
    /// The fields are set as the constructor leaves them: the base is set up and the other mouth is null.
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds a reference by delegating to the pre-built-model base.
    pub fn add_ref(&self, this: &dyn NetworkOccupantBase) -> u32 {
        self.base.add_ref(this)
    }

    /// Releases a reference by delegating to the pre-built-model base.
    pub fn release(&self, this: &dyn NetworkOccupantBase) -> u32 {
        self.base.release(this)
    }

    /// If the occupant was never initialized, returns true.
    /// Otherwise clears and releases the other mouth, then returns the base's shutdown result.
    pub fn shutdown(&self, this: &dyn NetworkOccupantBase) -> bool {
        if !this.is_initialized() {
            return true;
        }
        let other = self.other_end_occupant.borrow_mut().take();
        drop(other);
        self.base.shutdown(this)
    }

    /// Const accessor returning the tunnel occupant's class ID.
    pub fn get_gzclsid(&self) -> u32 {
        CLSID_TUNNEL_OCCUPANT
    }

    /// If the same pointer is given, does nothing.
    /// Otherwise adds a reference to the new occupant, stores it, and releases the old one.
    pub fn set_other_end_occupant(&self, occ: Option<&Rc<dyn NetworkOccupantInterface>>) {
        let same = match (self.other_end_occupant.borrow().as_ref(), occ) {
            (Some(a), Some(b)) => std::ptr::addr_eq(Rc::as_ptr(a), Rc::as_ptr(b)),
            (None, None) => true,
            _ => false,
        };
        if same {
            return;
        }
        let new = occ.cloned();
        let old = std::mem::replace(&mut *self.other_end_occupant.borrow_mut(), new);
        drop(old);
    }

    /// Returns the other-mouth field.
    pub fn get_other_end_occupant(&self) -> Option<Rc<dyn NetworkOccupantInterface>> {
        self.other_end_occupant.borrow().clone()
    }

    /// If already initialized, returns true.
    /// Otherwise runs the base init, clears the tunnel network flag (which turns the piece's translucency off), and
    /// returns the base's result.
    pub fn init(&self, this: &dyn PreBuiltModelHost) -> bool {
        if this.is_initialized() {
            return true;
        }
        let r = this.pre_built_model_init();
        this.clear_network_flag(TUNNEL_NETWORK_FLAG);
        r
    }

    /// Writes a version (u16 2), then the base's data. If that succeeds, writes a u8 1 followed by the other end as a serializable, or a u8 0 if there is no other end or it lacks the serializable interface.
    /// Returns true when the stream has no error.
    pub fn write(&self, this: &dyn PreBuiltModelHost, os: &dyn OStream) -> bool {
        os.set_uint16(TUNNEL_VERSION);
        if this.pre_built_model_write(os) {
            let other = self.other_end_occupant.borrow().clone();
            let ser = other.as_ref().and_then(framework::concrete_slot::role_of::<dyn Serializable, _>);
            match ser {
                None => {
                    os.set_uint8(0);
                }
                Some(s) => {
                    os.set_uint8(1);
                    ::av_lib::load_save::write_serializable_rc(os, Some(&s));
                }
            }
        }
        !os.get_error()
    }

    /// A version other than 2 returns false.
    /// After the base's read, reads a u8. The current other end is released; if the byte is set, the other end is read back as a tunnel occupant.
    /// Returns true when the stream has no error.
    pub fn read(&self, this: &dyn PreBuiltModelHost, is: &dyn IStream) -> bool {
        let mut version = 0u16;
        is.get_uint16(&mut version);
        if version != TUNNEL_VERSION {
            return false;
        }
        if this.pre_built_model_read(is) {
            let mut has = 0u8;
            is.get_uint8(&mut has);
            let old = self.other_end_occupant.borrow_mut().take();
            drop(old);
            if has != 0 {
                // Same interface identifier as the original (0x8a4bd52b). Its answer is the
                // tunnel's concrete face,
                // so it is read as `NetworkTunnelOccupantInterface` and then queried for the
                // `NetworkOccupantInterface` face
                // that `other_end_occupant` holds (the same object). Reading it straight as
                // `NetworkOccupantInterface`
                // found no alias and dropped the other end on load.
                let out: Option<Rc<dyn NetworkTunnelOccupantInterface>> =
                    ::av_lib::load_save::read_serializable(is, false).ok().flatten();
                *self.other_end_occupant.borrow_mut() = out.as_ref().and_then(tunnel_as_network_occupant);
            }
        }
        !is.get_error()
    }
}

/// The `NetworkOccupantInterface` face (0xa821ef94) of the other end. Read gets back its
/// `NetworkTunnelOccupantInterface` face (0x8a4bd52b), and both faces are the same object. The typed
/// query adds no reference, so the one the read took stays the one `other_end_occupant` owns.
fn tunnel_as_network_occupant(t: &Rc<dyn NetworkTunnelOccupantInterface>) -> Option<Rc<dyn NetworkOccupantInterface>> {
    t.as_network_occupant()
}

/// The network flag initialization clears on a tunnel piece (the translucent-piece flag).
pub const TUNNEL_NETWORK_FLAG: u32 = 0x4000;
/// Version number of the tunnel record, written on save and checked on load.
pub const TUNNEL_VERSION: u16 = 2;

/// What Init/Write/Read of the tunnel and bridge occupants call on the whole object: virtual slots
/// of NetworkOccupant and the NetworkOccupantWithPreBuiltModel bodies (non-virtual calls).
pub trait PreBuiltModelHost {
    /// Const query for whether the base occupant has been initialized.
    fn is_initialized(&self) -> bool;
    /// Clears the network flag on the occupant.
    fn clear_network_flag(&self, network_flag: u32);
    /// The `NetworkOccupantWithPreBuiltModel` part of the object and the whole object as its
    /// `NetworkOccupantBase`: what the base class's bodies receive.
    fn pre_built_model(&self) -> (&NetworkOccupantWithPreBuiltModel, &dyn NetworkOccupantBase);
    /// Runs the pre-built-model initialisation directly, not through virtual dispatch.
    fn pre_built_model_init(&self) -> bool {
        let (model, base) = self.pre_built_model();
        model.init(base)
    }
    /// Writes the pre-built-model data to the stream directly, not through virtual dispatch.
    fn pre_built_model_write(&self, os: &dyn OStream) -> bool {
        let (model, base) = self.pre_built_model();
        model.write(base, os)
    }
    /// Reads the pre-built-model data from the stream directly, not through virtual dispatch.
    fn pre_built_model_read(&self, is: &dyn IStream) -> bool {
        let (model, base) = self.pre_built_model();
        model.read(base, is)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::network_occupant_prebuilt_com::NetworkOccupantWithPreBuiltModelCom;
    use av_iface::prelude::RoleLookup;

    /// Read resolves the other end the same way the generic serializable read does, through the object the read tunnel answers for its class ID. That object plays both the network occupant and the tunnel occupant interfaces (a tunnel once lost its other end on load when it did not), and the other end is the same object at both portals.
    #[test]
    fn read_keeps_the_other_end_of_both_portals() {
        let a = NetworkOccupantWithPreBuiltModelCom::new_tunnel();
        let b = NetworkOccupantWithPreBuiltModelCom::new_tunnel();
        for (me, other) in [(&a, &b), (&b, &a)] {
            let ser: Rc<dyn Serializable> = Rc::clone(other) as Rc<dyn Serializable>;
            let face = Rc::clone(&ser).by_id(CLSID_TUNNEL_OCCUPANT).expect("tunnel answers its CLSID");
            assert!(face.role::<dyn NetworkOccupantInterface>().is_some(), "the class answer is a network occupant");
            let face = Rc::clone(&ser).by_id(CLSID_TUNNEL_OCCUPANT).unwrap();
            let t = face.role::<dyn NetworkTunnelOccupantInterface>().expect("the tunnel face");
            let occ = tunnel_as_network_occupant(&t).expect("other end as cISC4NetworkOccupant");
            let me_occ: Rc<dyn NetworkOccupantInterface> = Rc::clone(me) as Rc<dyn NetworkOccupantInterface>;
            assert!(!Rc::ptr_eq(&occ, &me_occ));
            let other_occ: Rc<dyn NetworkOccupantInterface> = Rc::clone(other) as Rc<dyn NetworkOccupantInterface>;
            assert!(Rc::ptr_eq(&occ, &other_occ), "the QI returns the same object");
            me.set_other_end_occupant(Some(&occ));
            assert!(me.get_other_end_occupant().is_some());
        }
        // Break the a <-> b reference cycle.
        a.set_other_end_occupant(None);
        b.set_other_end_occupant(None);
    }

    /// Records the flag calls the tunnel's Init makes on the whole object.
    #[derive(Default)]
    struct FlagHost {
        flags: std::cell::Cell<u32>,
    }

    impl PreBuiltModelHost for FlagHost {
        fn is_initialized(&self) -> bool {
            false
        }
        fn clear_network_flag(&self, network_flag: u32) {
            self.flags.set(self.flags.get() & !network_flag);
        }
        fn pre_built_model(&self) -> (&NetworkOccupantWithPreBuiltModel, &dyn NetworkOccupantBase) {
            unreachable!("the test host runs no pre-built-model body")
        }
        fn pre_built_model_init(&self) -> bool {
            true
        }
    }

    /// Behaviour: initialising a tunnel piece clears the 0x4000 network flag (which also turns its translucency
    /// off, the four vertex alphas back to 0xff), so a tunnel read from a save is written back without it.
    /// Why: `NetworkTunnelOccupant::Init` calls slot 0x58 of the network-occupant table, `ClearNetworkFlag`, with
    /// 0x4000 after the pre-built-model Init; the original's own load and save of the big city writes every tunnel
    /// back with alpha 0xff and without the flag.
    #[test]
    fn init_clears_the_tunnel_flag() {
        let host = FlagHost::default();
        host.flags.set(TUNNEL_NETWORK_FLAG | 0x2000);
        assert!(NetworkTunnelOccupant::new().init(&host));
        assert_eq!(host.flags.get(), 0x2000);
    }
}

/// A tunnel keeps its world-space data in the network occupant body. The other end is a separate occupant that is
/// shifted by its own call, so it is not followed here.
impl av_iface::world_translate::WorldTranslate for NetworkTunnelOccupant {
    fn translate_world(&self, dx_cells: i32, dz_cells: i32) {
        self.base.translate_world(dx_cells, dz_cells);
    }
}

#[cfg(test)]
mod tests_world_translate {
    use super::*;
    use av_iface::world_translate::WorldTranslate;

    #[test]
    fn tunnel_keeps_relative_offsets_and_other_end() {
        let t = NetworkTunnelOccupant::new();
        t.base.support_model_offset.set([0.0, 1.0, 0.0]);
        t.translate_world(256, 256);
        assert_eq!(t.base.support_model_offset.get(), [0.0, 1.0, 0.0]);
        assert!(t.other_end_occupant.borrow().is_none());
    }
}
