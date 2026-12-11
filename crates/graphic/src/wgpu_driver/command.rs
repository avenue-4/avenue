//! Port (speed): the render command stream. No original counterpart: the original's GL calls run
//! inline on the game thread; here everything below `GDriverInterface` is recorded as `RenderCmd`s and
//! applied in order to a `RenderSink`, so the same frame can later be executed on another thread
//! (multithread plan W2.3/W3). Executing a recording gives exactly the sink calls the direct path
//! would have made, in the same order, so the picture is identical.
//!
//! Calls that answer something (`read_pixels`, `lost`, `reinit`, framebuffer creation) cannot be
//! deferred: [`Recorder`] first executes what it has recorded (the queue is ordered, as GL's is),
//! then asks the inner sink directly (`execute_sync`).

use std::ops::Range;
use std::sync::Arc;

use super::gl_state::{DrawCall, GlState};
use super::mac_device::RenderSink;
use super::vertex::CanonicalVertex;

/// One recorded sink call. Geometry and pixel bytes live in the [`FrameRecording`] arenas.
pub enum RenderCmd {
    /// `RenderSink::draw`: vertices and indices are ranges of the arenas.
    Draw { state: Arc<GlState>, prim: u32, vertices: Range<usize>, indices: Option<Range<usize>> },
    /// `RenderSink::clear`.
    Clear { state: Box<GlState>, color: Option<[f32; 4]>, depth: Option<f32> },
    /// `RenderSink::present` (`MacOpenGL::Flip`).
    Present,
    /// `RenderSink::resize`.
    Resize { width: u32, height: u32 },
    /// `RenderSink::draw_pixels`; `bytes` is a range of the byte arena.
    DrawPixels {
        state: Box<GlState>,
        pos: (i32, i32),
        w: i32,
        h: i32,
        format: u32,
        ty: u32,
        bytes: Range<usize>,
        stride: usize,
    },
    /// `RenderSink::blit_framebuffer`.
    BlitFramebuffer { state: Box<GlState>, read: u32, draw: u32, src: [i32; 4], dst: [i32; 4], mask: u32, filter: u32 },
    /// `RenderSink::delete_framebuffer`.
    DeleteFramebuffer { fbo: u32 },
    /// `RenderSink::release_context`.
    ReleaseContext,
}

/// The commands of a stretch of frame plus the arenas they point into.
#[derive(Default)]
pub struct FrameRecording {
    pub cmds: Vec<RenderCmd>,
    pub vertices: Vec<CanonicalVertex>,
    pub indices: Vec<u32>,
    pub bytes: Vec<u8>,
}

impl FrameRecording {
    pub fn is_empty(&self) -> bool {
        self.cmds.is_empty()
    }

    /// Apply the commands to `sink` in recorded order, leaving the recording empty (arena
    /// capacity is kept for reuse).
    pub fn execute<S: RenderSink + ?Sized>(&mut self, sink: &mut S) {
        for cmd in std::mem::take(&mut self.cmds) {
            match cmd {
                RenderCmd::Draw { state, prim, vertices, indices } => sink.draw(DrawCall {
                    state,
                    prim,
                    vertices: self.vertices[vertices].to_vec(),
                    indices: indices.map(|r| self.indices[r].to_vec()),
                }),
                RenderCmd::Clear { state, color, depth } => sink.clear(&state, color, depth),
                RenderCmd::Present => sink.present(),
                RenderCmd::Resize { width, height } => sink.resize(width, height),
                RenderCmd::DrawPixels { state, pos, w, h, format, ty, bytes, stride } => {
                    sink.draw_pixels(&state, pos, w, h, format, ty, &self.bytes[bytes], stride);
                }
                RenderCmd::BlitFramebuffer { state, read, draw, src, dst, mask, filter } => {
                    sink.blit_framebuffer(&state, read, draw, src, dst, mask, filter);
                }
                RenderCmd::DeleteFramebuffer { fbo } => sink.delete_framebuffer(fbo),
                RenderCmd::ReleaseContext => sink.release_context(),
            }
        }
        self.vertices.clear();
        self.indices.clear();
        self.bytes.clear();
    }
}

/// A `RenderSink` that records into a [`FrameRecording`] and executes it on `inner` when asked
/// (`flush`) or when a call needs an answer. Inline mode: the game thread owns both.
pub struct Recorder<S: RenderSink> {
    pub inner: S,
    rec: FrameRecording,
}

impl<S: RenderSink> Recorder<S> {
    pub fn new(inner: S) -> Self {
        Self { inner, rec: FrameRecording::default() }
    }

    /// Take what has been recorded (to hand to another thread's `execute`).
    pub fn take(&mut self) -> FrameRecording {
        std::mem::take(&mut self.rec)
    }

    /// Execute everything recorded so far on the inner sink.
    pub fn flush(&mut self) {
        self.rec.execute(&mut self.inner);
    }

    /// Run `f` on the inner sink after the pending commands (calls that must answer now).
    pub fn execute_sync<R>(&mut self, f: impl FnOnce(&mut S) -> R) -> R {
        self.flush();
        f(&mut self.inner)
    }
}

impl<S: RenderSink> RenderSink for Recorder<S> {
    fn draw(&mut self, call: DrawCall) {
        self.draw_slices(&call.state, call.prim, &call.vertices, call.indices.as_deref());
    }
    /// Straight into the frame's arenas (kept between frames): no allocation per draw.
    fn draw_slices(&mut self, state: &Arc<GlState>, prim: u32, vertices: &[CanonicalVertex], indices: Option<&[u32]>) {
        let vertex_start = self.rec.vertices.len();
        self.rec.vertices.extend_from_slice(vertices);
        let indices = indices.map(|i| {
            let i0 = self.rec.indices.len();
            self.rec.indices.extend_from_slice(i);
            i0..self.rec.indices.len()
        });
        self.rec.cmds.push(RenderCmd::Draw {
            state: Arc::clone(state),
            prim,
            vertices: vertex_start..self.rec.vertices.len(),
            indices,
        });
    }
    fn clear(&mut self, state: &GlState, color: Option<[f32; 4]>, depth: Option<f32>) {
        self.rec.cmds.push(RenderCmd::Clear { state: Box::new(state.clone()), color, depth });
    }
    fn present(&mut self) {
        self.rec.cmds.push(RenderCmd::Present);
    }
    fn resize(&mut self, width: u32, height: u32) {
        self.rec.cmds.push(RenderCmd::Resize { width, height });
    }
    fn read_pixels(&mut self, x: i32, y: i32, w: i32, h: i32, format: u32, ty: u32, dst: &mut [u8], stride: usize) {
        self.execute_sync(|s| s.read_pixels(x, y, w, h, format, ty, dst, stride));
    }
    fn draw_pixels(
        &mut self,
        state: &GlState,
        pos: (i32, i32),
        w: i32,
        h: i32,
        format: u32,
        ty: u32,
        src: &[u8],
        stride: usize,
    ) {
        let b0 = self.rec.bytes.len();
        self.rec.bytes.extend_from_slice(src);
        self.rec.cmds.push(RenderCmd::DrawPixels {
            state: Box::new(state.clone()),
            pos,
            w,
            h,
            format,
            ty,
            bytes: b0..self.rec.bytes.len(),
            stride,
        });
    }
    fn lost(&mut self) -> bool {
        self.execute_sync(super::mac_device::RenderSink::lost)
    }
    fn reinit(&mut self) -> bool {
        self.execute_sync(super::mac_device::RenderSink::reinit)
    }
    fn release_context(&mut self) {
        self.rec.cmds.push(RenderCmd::ReleaseContext);
    }
    fn create_framebuffer(&mut self, width: i32, height: i32) -> Option<(u32, bool)> {
        self.execute_sync(|s| s.create_framebuffer(width, height))
    }
    fn blit_framebuffer(
        &mut self,
        state: &GlState,
        read: u32,
        draw: u32,
        src: [i32; 4],
        dst: [i32; 4],
        mask: u32,
        filter: u32,
    ) {
        self.rec.cmds.push(RenderCmd::BlitFramebuffer {
            state: Box::new(state.clone()),
            read,
            draw,
            src,
            dst,
            mask,
            filter,
        });
    }
    fn delete_framebuffer(&mut self, fbo: u32) {
        self.rec.cmds.push(RenderCmd::DeleteFramebuffer { fbo });
    }
}

#[cfg(test)]
mod tests {
    use super::super::null_sink::NullSink;
    use super::*;

    fn tri(state: &Arc<GlState>) -> DrawCall {
        DrawCall {
            state: Arc::clone(state),
            prim: 4,
            vertices: vec![CanonicalVertex::default(); 3],
            indices: Some(vec![0, 1, 2]),
        }
    }

    /// The recorder must hand the inner sink the same calls as a direct sink would see: the
    /// original's GL calls are ordered, so deferring them may not drop or reorder any
    ///.
    #[test]
    fn recorder_replays_same_calls_as_direct_sink() {
        // GlState is single-threaded by design; the Arc only shares it between the test and the recorder.
        #[allow(clippy::arc_with_non_send_sync)]
        let state = Arc::new(GlState::new(64, 64));
        let mut direct = NullSink::new(64, 64);
        direct.draw(tri(&state));
        direct.clear(&state, Some([0.0; 4]), Some(1.0));
        direct.draw(tri(&state));
        direct.present();

        let mut rec = Recorder::new(NullSink::new(64, 64));
        rec.draw(tri(&state));
        rec.clear(&state, Some([0.0; 4]), Some(1.0));
        rec.draw(tri(&state));
        rec.present();
        assert_eq!(rec.inner.counts.draws, 0, "nothing runs before the flush");
        rec.flush();
        assert_eq!(rec.inner.counts.draws, direct.counts.draws);
        assert_eq!(rec.inner.counts.vertices, direct.counts.vertices);
        assert_eq!(rec.inner.counts.clears, direct.counts.clears);
        assert_eq!(rec.inner.counts.presents, direct.counts.presents);
    }

    /// The borrowed-geometry path records into the arenas without a vector per draw: after the
    /// first frame the arenas keep their capacity, and a replay gives the sink the same calls as
    /// the owned path.
    #[test]
    fn slice_draws_reuse_the_frame_arenas() {
        // GlState is single-threaded by design; the Arc only shares it between the test and the recorder.
        #[allow(clippy::arc_with_non_send_sync)]
        let state = Arc::new(GlState::new(8, 8));
        let verts = [CanonicalVertex::default(); 3];
        let mut rec = Recorder::new(NullSink::new(8, 8));
        for _ in 0..64 {
            rec.draw_slices(&state, 4, &verts, Some(&[0, 1, 2]));
        }
        rec.flush();
        assert_eq!(rec.inner.counts.draws, 64);
        assert_eq!(rec.inner.counts.vertices, 192);
        let (v_cap, i_cap) = (rec.rec.vertices.capacity(), rec.rec.indices.capacity());
        assert!(v_cap >= 192 && i_cap >= 192);
        for _ in 0..64 {
            rec.draw_slices(&state, 4, &verts, Some(&[0, 1, 2]));
        }
        assert_eq!((rec.rec.vertices.capacity(), rec.rec.indices.capacity()), (v_cap, i_cap), "no regrowth");
        rec.flush();
        assert_eq!(rec.inner.counts.draws, 128);
    }

    /// A call that answers (glReadPixels) must see every earlier draw, as GL's ordered queue does.
    #[test]
    fn sync_call_flushes_pending_commands() {
        // GlState is single-threaded by design; the Arc only shares it between the test and the recorder.
        #[allow(clippy::arc_with_non_send_sync)]
        let state = Arc::new(GlState::new(8, 8));
        let mut rec = Recorder::new(NullSink::new(8, 8));
        rec.draw(tri(&state));
        let mut dst = [1u8; 16];
        rec.read_pixels(
            0,
            0,
            2,
            2,
            super::super::gl_pixels::gl::RGBA,
            super::super::gl_pixels::gl::UNSIGNED_BYTE,
            &mut dst,
            8,
        );
        assert_eq!(rec.inner.counts.draws, 1);
        assert_eq!(rec.inner.counts.read_pixels, 1);
    }

    /// Same scene through `Renderer` directly and through the recorder: identical target pixels.
    /// Skipped without a wgpu adapter.
    #[test]
    fn recorder_matches_direct_renderer_pixels() {
        use super::super::render::Renderer;
        let (Some(mut a), Some(b)) = (Renderer::new_headless(64, 64), Renderer::new_headless(64, 64)) else {
            return;
        };
        // GlState is single-threaded by design; the Arc only shares it between the test and the recorder.
        #[allow(clippy::arc_with_non_send_sync)]
        let state = Arc::new(GlState::new(64, 64));
        let mut v = [CanonicalVertex::default(); 3];
        for (i, (x, y)) in [(4.0f32, 4.0f32), (60.0, 4.0), (30.0, 60.0)].into_iter().enumerate() {
            v[i].0 = [x.to_bits(), y.to_bits(), 0.5f32.to_bits(), 0xff33_88ff, 0, 0, 0, 0];
        }
        let call = || DrawCall { state: Arc::clone(&state), prim: 4, vertices: v.to_vec(), indices: None };
        a.draw(call());
        a.submit();
        let mut rec = Recorder::new(b);
        rec.draw(call());
        rec.flush();
        rec.inner.submit();
        assert_eq!(a.read_target_pixels(), rec.inner.read_target_pixels());
    }
}
