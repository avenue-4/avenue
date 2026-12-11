//! This module exists only in Avenue: a `RenderSink` that renders nothing, for headless test runs
//! without a GPU (the test kernel). Everything above the sink stays the production code: the
//! driver, its texture and primitive managers, the Mac shim's device and display objects
//! (`MacDevice`) and its GL state. Only the wgpu work below the seam is gone.
//!
//! Behaviour the game can observe (design R4): reading pixels back answers zeros (colour and
//! depth), so `CopyColorBuffer` snapshots (the region thumbnail of a save) are black and any pixel
//! or depth pick finds nothing; drawing pixels is dropped. The context is never lost (as on the
//! Mac).

use super::gl_pixels;
use super::gl_state::{DrawCall, GlState};
use super::mac_device::RenderSink;
use super::render::DxtPath;
use super::vertex::CanonicalVertex;
use framework::cast::*;
use std::sync::Arc;

/// What reached the sink, for tests and the kernel's diagnostics.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NullCounts {
    pub draws: u64,
    pub vertices: u64,
    pub clears: u64,
    pub presents: u64,
    pub resizes: u64,
    pub read_pixels: u64,
    pub draw_pixels: u64,
    pub release_contexts: u64,
}

/// The null sink: a back buffer size and counters, no pixels.
#[derive(Debug)]
pub struct NullSink {
    pub width: u32,
    pub height: u32,
    pub counts: NullCounts,
    pub dxt_path: DxtPath,
}

impl NullSink {
    /// A sink with a `width`×`height` back buffer.
    pub fn new(width: u32, height: u32) -> Self {
        // Compressed: the texture manager takes the same path as on a GPU
        // with BC support (the Mac's glCompressedTexImage2DARB uploads).
        Self { width, height, counts: NullCounts::default(), dxt_path: DxtPath::Compressed }
    }
}

/// Zeroes the `w`×`h` client rectangle (rows `stride` bytes apart).
fn zero_rows(w: i32, h: i32, bpp: usize, dst: &mut [u8], stride: usize) {
    if w <= 0 || h <= 0 || bpp == 0 {
        return;
    }
    for r in 0..h.wrap::<usize>() {
        let at = r * stride;
        let end = (at + w.wrap::<usize>() * bpp).min(dst.len());
        if at < end {
            dst[at..end].fill(0);
        }
    }
}

impl RenderSink for NullSink {
    fn draw(&mut self, call: DrawCall) {
        self.counts.draws += 1;
        self.counts.vertices += call.vertices.len() as u64;
    }
    fn draw_slices(
        &mut self,
        _state: &Arc<GlState>,
        _prim: u32,
        vertices: &[CanonicalVertex],
        _indices: Option<&[u32]>,
    ) {
        self.counts.draws += 1;
        self.counts.vertices += vertices.len() as u64;
    }
    fn clear(&mut self, _state: &GlState, _color: Option<[f32; 4]>, _depth: Option<f32>) {
        self.counts.clears += 1;
    }
    fn present(&mut self) {
        self.counts.presents += 1;
    }
    fn resize(&mut self, width: u32, height: u32) {
        self.counts.resizes += 1;
        self.width = width;
        self.height = height;
    }
    /// Every pixel reads as 0 (the trait's "outside the buffer" value).
    fn read_pixels(&mut self, _x: i32, _y: i32, w: i32, h: i32, format: u32, ty: u32, dst: &mut [u8], stride: usize) {
        self.counts.read_pixels += 1;
        zero_rows(w, h, gl_pixels::bytes_per_pixel(format, ty), dst, stride);
    }
    fn draw_pixels(
        &mut self,
        _state: &GlState,
        _pos: (i32, i32),
        _w: i32,
        _h: i32,
        _format: u32,
        _ty: u32,
        _src: &[u8],
        _stride: usize,
    ) {
        self.counts.draw_pixels += 1;
    }
    fn lost(&mut self) -> bool {
        false
    }
    fn reinit(&mut self) -> bool {
        true
    }
    fn release_context(&mut self) {
        self.counts.release_contexts += 1;
    }
}

impl super::DriverSink for NullSink {
    fn resize_window(&mut self, _width: u32, _height: u32) {}
    fn read_back(&mut self) -> Vec<u8> {
        vec![0; (self.width * self.height * 4) as usize]
    }
    fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }
    fn dxt_path(&self) -> DxtPath {
        self.dxt_path
    }
    fn force_cpu_dxt(&mut self) {
        self.dxt_path = DxtPath::Cpu;
    }
}

#[cfg(test)]
mod tests;
