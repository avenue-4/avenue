//! The camera type lives in `av_iface::s3dlib::s3d_camera`.
//! Interfaces in the lower crates take it by type, so it sits at the base and av_scene3d re-exports it.

pub use av_iface::s3dlib::scene_camera::*;
