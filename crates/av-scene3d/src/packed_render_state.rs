//! `PackedRenderStateBits`: the record lives in `av_iface::s3dlib::packed_render_state` (the
//! draw context, which the interfaces take by type, holds it); av_scene3d re-exports it.

pub use av_iface::s3dlib::packed_render_state::*;
