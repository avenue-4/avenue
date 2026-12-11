//! Software blit helpers: the alpha blit system service, the buffer helpers, and the image utilities.
//! * [`tables`] — the five lookup tables used by the alpha blits, and the initialisation that fills them.
//! * [`clip`] — `GenericBufferClip` / `GenericBufferClipStretch`, the clipping every blit entry point performs.
//! * [`buffer_extra`] — the other buffer helpers: `ClipLineToRect`, `DrawRaisedRect`, `DrawRectangleOutline`, `FillEllipse` and `DrawTriangle`.
//! * [`alpha`] — the free-standing blit functions (`AlphaBlt`*, `ShadeBlt`*, `AlphaBltSelfAlpha`, `AlphaBltHalfAlpha`…, clipped and `NoClip` variants).
//! * [`alpha_blt`] — the system service that exposes them, plus `AlphaSurfaceFromFile` / `MaskSurfaceFromFile`.
//! * [`alpha_draw`] — `AlphaFill` and `DrawLineAntialiased`, the other two drawing functions of the alpha module.
//! * [`draw_extra`] — `DrawBltTiled`, `DrawBltStretch`, `DrawBltEdge`, `DrawRaisedRect` and the rectangle outlines.
//! * [`draw_circle`] — the circle drawing function.
//! * [`flood_fill`] — flood fill; intentionally not a faithful reproduction, since the function it mirrors is broken (see there).
//! * [`image_util`] — color-key-to-alpha and texture tint helpers.
//!   The loops that walk a colour surface directly (in the alpha blits and the circle drawing) step through it pixel for pixel, reproducing their quirks: unmasked table indices and the 2×2 stretch steps. Every surface access is bounds checked. Where such a walk would read or write outside a surface (undefined behaviour in the source: it touches whatever memory lies around the buffer), the read yields 0, the write is dropped, and the loop continues, skipping that access, so everything inside the surface is still drawn. Parts of a walk that can only touch memory outside are stepped over without being run. The flood fill treats pixels outside the surface as not matching.

pub mod alpha;
pub mod alpha_blt;
pub mod alpha_draw;
pub mod buffer_extra;
pub mod clip;
pub mod draw_circle;
pub mod draw_extra;
pub mod flood_fill;
pub mod image_util;
mod surf;
pub mod tables;

pub use alpha_blt::{AlphaBlt, AlphaBltInterface};
pub use clip::{generic_buffer_clip, generic_buffer_clip_stretch};
pub use tables::{get_alpha_level_count, init_alpha_system};
