//! Sets the module's static values. Memory pooling is handled by Rust's ownership (`Rc`/`Box`), so only the constant values are kept here.

/// `0.0`, a module-local copy of the shared zero-percentage constant.
pub const K_PERCENTAGE_ZERO: f32 = 0.0;
/// `1.0` (bit pattern `0x3f800000`), the shared one-hundred-percentage constant.
pub const K_PERCENTAGE_ONE_HUNDRED: f32 = 1.0;
/// Size of a grid element in bytes: `0x28`.
pub const GRID_ELEMENT_ALLOCATOR: u32 = 0x28;
/// Allocator size for grid element lists: `0x18`.
pub const GRID_ELEMENT_LIST_ALLOCATOR: u32 = 0x18;

/// Sets the constants above and builds a general fast allocator, dropped at exit, whose nine size classes are 8, 16, ..., 2048 bytes, doubling at each step.
pub const GRID_ELEMENT_ALLOCATOR_SIZES: [u32; 9] = [8, 16, 32, 64, 128, 256, 512, 1024, 2048];
