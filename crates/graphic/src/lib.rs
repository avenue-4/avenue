//! `Frame` Graphic — faithful port of `SimCity` 4's graphic module
//!: PixelBuffer and its pixel formats, the draw
//! context hierarchy, the `SimGL` driver interface and fonts.
//!
//! Everything above the driver follows the original code; the driver
//! itself (`nSGLDX7::cGDriver`, DirectX 7 on Windows / an OpenGL shim on the
//! Mac) is replaced by a wgpu backend behind the same interface.

pub mod blitter;
pub mod blt;
pub mod buffer;
pub mod buffer_extra;
pub mod color_type;
pub mod director;
pub mod draw;
pub mod font;
pub mod ids;
pub mod services;
pub mod simgl;
pub mod simgl_help;
pub mod surface;
mod thread_state;
pub mod wgpu_driver;

pub use buffer::{BufferHardwareCache, BufferInterface, BufferShader, BufferVirtuals, PixelBuffer};
pub use color_type::{BufferColorType, ct};
pub use surface::{BltInfo, BufferSurfaceDesc};
