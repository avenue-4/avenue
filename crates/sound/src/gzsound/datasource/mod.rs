//! Segment data sources (resource type 0x2026960B): XA, `UTalk` and WAV, and
//! the creator that probes them in that order.

pub mod creator;
pub mod stream;
pub mod utalk;
pub mod utalk_codec;
pub mod wav;
pub mod xa;
