//! The COM-facing side of the material service. `CreateMaterial` lives in [`crate::material`].
//! The reference count is kept on this type; service registration is handled by the framework.

use framework::cast::*;
use std::cell::Cell;

/// Interface ID for the material manager interface.
pub const IID_IS3D_MATERIAL_MANAGER: u32 = 0xFAC0_E21A;
/// The IID of the system service interface, which is the system service subobject.
pub const IID_IGZ_SYSTEM_SERVICE: u32 = 0x287F_B697;

/// What the interface lookup hands out: which subobject of the original answers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MaterialManagerFace {
    /// The material manager interface.
    Manager,
    /// The system service subobject, which implements the system service interface.
    SystemService,
    /// The base unknown interface (`Object`, IID 1).
    Unknown,
}

/// `MaterialManager`: the reference count of its `Unknown` base.
#[derive(Debug, Default)]
pub struct MaterialManagerCom {
    /// The reference count of the base unknown interface.
    ref_count: Cell<u32>,
}

impl MaterialManagerCom {
    pub fn new() -> Self {
        Self::default()
    }

    /// Answers with `this` for its own interface ID. Any other ID is delegated to the embedded service object, which handles the framework's unknown interface (ID 1).
    /// A successful answer adds a reference.
    pub fn query_interface(&self, iid: u32) -> Option<MaterialManagerFace> {
        let face = match iid {
            IID_IS3D_MATERIAL_MANAGER => MaterialManagerFace::Manager,
            IID_IGZ_SYSTEM_SERVICE => MaterialManagerFace::SystemService,
            1 => MaterialManagerFace::Unknown,
            _ => return None,
        };
        self.add_ref();
        Some(face)
    }

    /// Increments the reference count, delegating to the embedded service's count.
    pub fn add_ref(&self) -> u32 {
        let n = self.ref_count.get().wrapping_add(1);
        self.ref_count.set(n);
        n
    }

    /// Decrements the reference count. The object is not freed here at zero; the owner drops it.
    pub fn release(&self) -> u32 {
        let n = self.ref_count.get();
        if n >= 2 {
            self.ref_count.set(n - 1);
            return n - 1;
        }
        self.ref_count.set(0);
        0
    }

    /// The reference count.
    pub fn ref_count(&self) -> u32 {
        self.ref_count.get()
    }

    /// Always returns false and leaves any output untouched; creating instances by ID is not implemented.
    pub fn create_material_instance_id(&self, _id: u32) -> bool {
        false
    }

    /// Always returns false and leaves any output untouched; creating instances by name is not implemented.
    pub fn create_material_instance_name(&self, _name: &str) -> bool {
        false
    }

    /// Always returns false and leaves any output untouched; creating variants is not implemented.
    pub fn create_material_variant(&self, _material: &crate::material::Material, _variant: u32) -> bool {
        false
    }

    /// Writes "Nothing to report" into `out` and returns the length written.
    pub fn get_stats_string(&self, out: &mut String) -> i32 {
        *out = String::from("Nothing to report");
        out.len().trunc::<i32>()
    }
}

impl Drop for MaterialManagerCom {
    /// Dropping only runs the base service teardown; there is nothing else to release.
    fn drop(&mut self) {}
}
