//! This exists only in Avenue (owner decision 2026-11-20): the game's readbacks are at scale 1,
//! identical to the original's. `HiDPI` renders the player's 3D at the window's physical resolution
//! (`Renderer::set_render_scale`), and a pixel readback of that frame would answer the 2x2 mean of
//! each block: a region thumbnail in a save, an album snapshot or the snapshot-to-file function's
//! file would then differ from the original's, whose window is never high-DPI.
//!
//! A readback scope ([`Renderer::begin_readback_scale1`] .. [`Renderer::end_readback_scale1`])
//! renders what the game draws inside it at scale 1 into a target pair of its own: the targets of
//! the other scale are swapped in (made once, then kept: no per-frame cost, and nothing at all at
//! scale 1), the backing store's framebuffer objects too, under the same names (`fbo_swap_scale`).
//! At the end the player's targets come back as they were; framebuffers made or dropped inside the
//! scope are mirrored. Scopes nest (only the outermost swaps).

use framework::collections::HashMap;

use super::Renderer;
use super::fbo::Framebuffer;

/// The target pair (and framebuffers) of the scale not in use, kept between scopes.
pub(in crate::wgpu_driver) struct Spare {
    size: (u32, u32),
    color: wgpu::Texture,
    color_view: wgpu::TextureView,
    depth: wgpu::Texture,
    depth_view: wgpu::TextureView,
    fbos: HashMap<u32, Framebuffer>,
}

/// An open scope: the scale to go back to (None: the renderer was already at 1, nothing
/// swapped), a scale the front end asked for meanwhile, and how many scopes are open.
pub(in crate::wgpu_driver) struct Scope {
    saved: Option<u32>,
    pending: Option<u32>,
    depth: u32,
}

impl Scope {
    /// The scale of the player's frame (the one the scope will restore).
    pub(super) fn saved_scale(&self) -> u32 {
        self.pending.or(self.saved).unwrap_or(1)
    }
}

impl Renderer {
    /// Opens a readback scope (see the module doc): from here the draws go to scale-1 targets.
    pub fn begin_readback_scale1(&mut self) {
        if let Some(open) = self.readback.as_mut() {
            open.depth += 1;
            return;
        }
        if self.scale == 1 || self.released {
            self.readback = Some(Scope { saved: None, pending: None, depth: 1 });
            return;
        }
        self.submit();
        let (w, h) = (self.width, self.height);
        let mut spare = match self.spare.take() {
            Some(s) if s.size == (w, h) => s,
            _ => {
                let (color, color_view, depth, depth_view) = Self::make_targets(&self.device, w, h);
                Spare { size: (w, h), color, color_view, depth, depth_view, fbos: HashMap::default() }
            }
        };
        self.swap_targets(&mut spare);
        self.fbo_swap_scale(&mut spare.fbos, 1);
        self.readback = Some(Scope { saved: Some(self.scale), pending: None, depth: 1 });
        self.scale = 1;
        // The spare now holds the player's targets (and framebuffers) until the scope ends.
        spare.size = (w, h);
        self.spare = Some(spare);
    }

    /// Closes the scope [`Renderer::begin_readback_scale1`] opened: the outermost one puts the
    /// player's targets back, as they were before it.
    pub fn end_readback_scale1(&mut self) {
        let Some(open) = self.readback.as_mut() else { return };
        if open.depth > 1 {
            open.depth -= 1;
            return;
        }
        let Some(Scope { saved, pending, .. }) = self.readback.take() else { return };
        let Some(scale) = saved else {
            // Nothing was swapped; a scale asked for inside the scope applies now.
            if let Some(p) = pending {
                self.set_render_scale(p);
            }
            return;
        };
        let scale = pending.unwrap_or(scale);
        let Some(mut spare) = self.spare.take() else {
            self.set_render_scale(scale);
            return;
        };
        self.submit();
        self.scale = scale;
        if spare.size == (self.width, self.height) {
            self.swap_targets(&mut spare);
        } else {
            // The back buffer changed size (or the player's scale changed) inside the scope: the
            // player's targets are made anew; the scale-1 ones of this scope are kept for the next.
            let (color, color_view, depth, depth_view) =
                Self::make_targets(&self.device, self.width * scale, self.height * scale);
            let mut fresh = Spare {
                size: (self.width, self.height),
                color,
                color_view,
                depth,
                depth_view,
                fbos: HashMap::default(),
            };
            self.swap_targets(&mut fresh);
            spare.color = fresh.color;
            spare.color_view = fresh.color_view;
            spare.depth = fresh.depth;
            spare.depth_view = fresh.depth_view;
            spare.fbos.clear();
        }
        spare.size = (self.width, self.height);
        self.fbo_swap_scale(&mut spare.fbos, scale);
        self.spare = Some(spare);
    }

    /// A scale change while a scope is open (the front end follows the window): taken when the
    /// scope ends. True when it was taken here.
    pub(super) fn defer_scale_in_readback(&mut self, scale: u32) -> bool {
        let Some(open) = self.readback.as_mut() else { return false };
        if open.saved.is_some_and(|s| s != scale) {
            // The player's targets of the old scale are not reused.
            if let Some(s) = self.spare.as_mut() {
                s.size = (0, 0);
            }
        }
        open.pending = Some(scale);
        true
    }

    /// Whether a readback scope is open.
    pub fn in_readback_scale1(&self) -> bool {
        self.readback.is_some()
    }

    /// The scale of the player's frame (the one a scope will restore; the scale otherwise).
    pub fn frame_scale(&self) -> u32 {
        self.readback.as_ref().map_or(self.scale, Scope::saved_scale)
    }

    fn swap_targets(&mut self, s: &mut Spare) {
        std::mem::swap(&mut self.color, &mut s.color);
        std::mem::swap(&mut self.color_view, &mut s.color_view);
        std::mem::swap(&mut self.depth, &mut s.depth);
        std::mem::swap(&mut self.depth_view, &mut s.depth_view);
    }
}
