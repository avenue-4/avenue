//! `DrawContext` is defined in `av_iface::s3dlib::draw_context` and sits at the base because the interface traits take it by type (model-instance drawing and view-object updates). av_scene3d re-exports it.
//! The members that need av_scene3d's mesh builder (`DrawBoundingBox`, `RenderModelInstance`) are in [`DrawContextModel`], in `crate::model`.

pub use crate::model::DrawContextModel;
pub use av_iface::s3dlib::draw_context::*;
