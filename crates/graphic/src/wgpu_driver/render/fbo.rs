//! Framebuffer objects for the backing store, emulating the GL framebuffer and blit extensions on wgpu.
//! Creating the store makes one framebuffer with an RGBA colour attachment and a `DEPTH_COMPONENT24` renderbuffer, both the size of the viewport. Saving copies the back buffer into the store. Restoring and translated view updates copy the store back into the back buffer. All of them copy colour and depth, with filter `GL_NEAREST`.
//! Here a framebuffer is a colour texture in the back buffer's format and a `Depth32Float` texture (the back buffer's depth format, see `DEPTH_FORMAT`; 24-bit depth is kept as a float here too). A blit is a pass that copies the nearest source texel for each destination pixel, colour and depth together.
//! `copy_texture_to_texture` cannot do this in general: wgpu copies depth only as whole textures, and the store is blitted in part and shifted.
//! A blit that moves the whole framebuffer one to one (saving or restoring the whole view) is a texture copy, see `blit_as_copy`. Either way the blit is encoded after the batched draws in one command buffer, submitted once.
//! GL semantics kept: names are never 0 and stay allocated when the framebuffer is incomplete (a zero or oversized renderbuffer). Blits from or to an incomplete or unknown framebuffer do nothing (`GL_INVALID_FRAMEBUFFER_OPERATION` / `GL_INVALID_OPERATION`). The blit is clipped by the scissor box when the scissor test is on, and bypasses the rest of the fragment pipeline (no blending, depth test or write masks). Destination pixels whose source is outside the read framebuffer keep their value. Rectangles may be flipped or scaled (nearest texel).
//! Not modelled: `GL_LINEAR` (only `GL_NEAREST` is ever passed) and stencil (the store has no stencil buffer).

use framework::collections::HashMap;

use super::{COLOR_FORMAT, DEPTH_FORMAT, Renderer};
use crate::wgpu_driver::gl_state::GlState;
use framework::cast::*;

/// `GL_COLOR_BUFFER_BIT`.
pub const COLOR_BUFFER_BIT: u32 = 0x4000;
/// `GL_DEPTH_BUFFER_BIT`.
pub const DEPTH_BUFFER_BIT: u32 = 0x100;

/// A framebuffer's colour and depth textures.
#[derive(Clone)]
pub(super) struct Targets {
    color: wgpu::Texture,
    depth: wgpu::Texture,
}

/// One framebuffer object: the size its renderbuffers were given, and its
/// textures when that made it complete.
pub(super) struct Framebuffer {
    width: i32,
    height: i32,
    targets: Option<Targets>,
}

/// The context's framebuffer objects and the blit pipelines.
#[derive(Default)]
pub(super) struct Framebuffers {
    map: HashMap<u32, Framebuffer>,
    /// The last name handed out (glGenFramebuffersEXT starts at 1).
    last: u32,
    pipelines: HashMap<(bool, bool), wgpu::RenderPipeline>,
    bgl: Option<wgpu::BindGroupLayout>,
    /// The blit pass's rectangles, with the words last written into it: a blit with the same
    /// rectangles (every partial restore of a still view) writes nothing.
    uniform: Option<(wgpu::Buffer, [u32; 12])>,
    /// The bind group of the last source framebuffer read by the pass (colour and depth
    /// textures it was made for).
    source_group: Option<(wgpu::Texture, wgpu::Texture, wgpu::BindGroup)>,
    /// Tests: every blit drawn by the pass, the reference the copies are compared with.
    #[cfg(test)]
    force_pass: bool,
}

/// A colour + depth texture pair of `w`×`h`.
pub(super) fn make_fbo_targets(device: &wgpu::Device, w: u32, h: u32, label: &str) -> Targets {
    let size = wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 };
    let usage = wgpu::TextureUsages::RENDER_ATTACHMENT
        | wgpu::TextureUsages::TEXTURE_BINDING
        | wgpu::TextureUsages::COPY_SRC
        | wgpu::TextureUsages::COPY_DST;
    let mk = |format| {
        device.create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage,
            view_formats: &[],
        })
    };
    Targets { color: mk(COLOR_FORMAT), depth: mk(DEPTH_FORMAT) }
}

/// The textures of a renderbuffer pair of that size, or None when
/// glCheckFramebufferStatusEXT would not answer complete.
fn complete_targets(device: &wgpu::Device, w: i32, h: i32) -> Option<Targets> {
    let max = i64::from(device.limits().max_texture_dimension_2d);
    if w <= 0 || h <= 0 || i64::from(w) > max || i64::from(h) > max {
        return None;
    }
    Some(make_fbo_targets(device, w.cast_unsigned(), h.cast_unsigned(), "framebuffer object"))
}

impl Renderer {
    /// glGenFramebuffersEXT + the two renderbuffers + glCheckFramebufferStatusEXT.
    pub(super) fn fbo_create(&mut self, width: i32, height: i32) -> (u32, bool) {
        self.fbos.last = self.fbos.last.wrapping_add(1).max(1);
        let id = self.fbos.last;
        let targets = self.fbo_complete_targets(width, height);
        let complete = targets.is_some();
        self.fbos.map.insert(id, Framebuffer { width, height, targets });
        (id, complete)
    }

    /// glDeleteFramebuffersEXT (unknown names and 0 are ignored, as GL does).
    pub(super) fn fbo_delete(&mut self, id: u32) {
        self.fbos.map.remove(&id);
    }

    /// The framebuffers of the old device made again on this one (after a
    /// device loss, `reinit`): same names and sizes, contents cleared. The
    /// Mac's context is never lost; this keeps sMacBackingStoreFBO valid.
    pub(super) fn fbo_carry_over(&mut self, old: Framebuffers) {
        self.fbos.last = old.last;
        // order-free: each framebuffer is rebuilt under its own name; the GPU allocation order has no output
        for (id, f) in old.map {
            let targets = f.targets.as_ref().and_then(|_| self.fbo_complete_targets(f.width, f.height));
            self.fbos.map.insert(id, Framebuffer { width: f.width, height: f.height, targets });
        }
    }

    /// `HiDPI` (`Renderer::set_render_scale`): a framebuffer of `w`×`h` back-buffer
    /// pixels has textures of that size times the scale, as the back buffer.
    fn fbo_complete_targets(&self, w: i32, h: i32) -> Option<Targets> {
        self.fbo_targets_at(w, h, self.scale)
    }

    fn fbo_targets_at(&self, w: i32, h: i32, scale: u32) -> Option<Targets> {
        if w <= 0 || h <= 0 {
            return None;
        }
        let s = scale.cast_signed();
        complete_targets(&self.device, w.saturating_mul(s), h.saturating_mul(s))
    }

    /// The game's readbacks at scale 1 (`super::readback`): `other` becomes this context's
    /// framebuffers at `scale` (same names and sizes; one already there of the same size is
    /// kept with its contents, a missing one made, one this context has not dropped) and the two
    /// sets are swapped, so the names the game holds stay valid at either scale.
    pub(super) fn fbo_swap_scale(&mut self, other: &mut HashMap<u32, Framebuffer>, scale: u32) {
        // order-free: each entry is kept or dropped on its own; no output depends on the visit order
        other.retain(|id, f| self.fbos.map.get(id).is_some_and(|g| (g.width, g.height) == (f.width, f.height)));
        // order-free: each framebuffer is made under its own name; the GPU allocation order has no output
        for (id, f) in &self.fbos.map {
            if !other.contains_key(id) {
                let targets = f.targets.as_ref().and_then(|_| self.fbo_targets_at(f.width, f.height, scale));
                other.insert(*id, Framebuffer { width: f.width, height: f.height, targets });
            }
        }
        std::mem::swap(&mut self.fbos.map, other);
    }

    /// The textures and size of framebuffer `id` (0: the back buffer), the size in texture
    /// pixels (the `HiDPI` scale applied).
    fn fbo_targets(&self, id: u32) -> Option<(Targets, i32, i32)> {
        let s = self.scale.cast_signed();
        if id == 0 {
            // The back buffer's own size: `back buffer * scale`, held to the device limit as its textures are.
            let (tw, th) = self.target_size();
            return Some((
                Targets { color: self.color.clone(), depth: self.depth.clone() },
                i32::try_from(tw).unwrap_or(i32::MAX),
                i32::try_from(th).unwrap_or(i32::MAX),
            ));
        }
        let f = self.fbos.map.get(&id)?;
        Some((f.targets.clone()?, f.width * s, f.height * s))
    }

    fn fbo_pipeline(&mut self, color: bool, depth: bool) -> (wgpu::RenderPipeline, wgpu::BindGroupLayout) {
        if self.fbos.bgl.is_none() {
            let tex = |binding, sample_type| wgpu::BindGroupLayoutEntry {
                binding,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type,
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            };
            let bgl = self.device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("framebuffer blit"),
                entries: &[
                    wgpu::BindGroupLayoutEntry {
                        binding: 0,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Buffer {
                            ty: wgpu::BufferBindingType::Uniform,
                            has_dynamic_offset: false,
                            min_binding_size: None,
                        },
                        count: None,
                    },
                    tex(1, wgpu::TextureSampleType::Float { filterable: false }),
                    tex(2, wgpu::TextureSampleType::Depth),
                ],
            });
            self.fbos.bgl = Some(bgl);
        }
        let bgl = self.fbos.bgl.clone().unwrap();
        if let Some(p) = self.fbos.pipelines.get(&(color, depth)) {
            return (p.clone(), bgl);
        }
        let module = self.device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("framebuffer blit"),
            source: wgpu::ShaderSource::Wgsl(include_str!("../fbo_blit.wgsl").into()),
        });
        let layout = self.device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: None,
            bind_group_layouts: &[Some(&bgl)],
            immediate_size: 0,
        });
        let entry = match (color, depth) {
            (true, true) => "fs_both",
            (true, false) => "fs_color",
            _ => "fs_depth",
        };
        let color_target =
            [Some(wgpu::ColorTargetState { format: COLOR_FORMAT, blend: None, write_mask: wgpu::ColorWrites::ALL })];
        let p = self.device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("framebuffer blit"),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs_full"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some(entry),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                targets: if color { &color_target } else { &[] },
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: depth.then(|| wgpu::DepthStencilState {
                format: DEPTH_FORMAT,
                depth_write_enabled: Some(true),
                depth_compare: Some(wgpu::CompareFunction::Always),
                stencil: wgpu::StencilState::default(),
                bias: wgpu::DepthBiasState::default(),
            }),
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        });
        self.fbos.pipelines.insert((color, depth), p.clone());
        (p, bgl)
    }

    /// glBlitFramebufferEXT(src, dst, mask, `GL_NEAREST`) from `read` to `draw`.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn fbo_blit(
        &mut self,
        state: &GlState,
        read: u32,
        draw: u32,
        src: [i32; 4],
        dst: [i32; 4],
        mask: u32,
        _filter: u32,
    ) {
        let (color, depth) = (mask & COLOR_BUFFER_BIT != 0, mask & DEPTH_BUFFER_BIT != 0);
        if self.released || !(color || depth) {
            return;
        }
        let (Some((rt, rw, rh)), Some((dt, dw, dh))) = (self.fbo_targets(read), self.fbo_targets(draw)) else { return };
        // The blit writes the backing store, or somewhere in the back buffer.
        if draw == 0 {
            self.mark_all_dirty();
        } else {
            self.dirty_store_written();
        }
        if src[0] == src[2] || src[1] == src[3] || dst[0] == dst[2] || dst[1] == dst[3] {
            return;
        }
        // HiDPI (`Renderer::set_render_scale`): the rectangles and the scissor box are
        // in back-buffer pixels, the framebuffers' textures (`fbo_targets`) in target pixels.
        let s = self.scale.cast_signed();
        // A framebuffer is made only when it fits the device (`size * s`), but the back buffer is held
        // to the limit: its rectangles are held to the target the device really gave it.
        let limited =
            self.target_size() != (self.width.saturating_mul(self.scale), self.height.saturating_mul(self.scale));
        let scaled = |r: [i32; 4], id: u32, w: i32, h: i32| {
            if id == 0 && limited {
                super::scale_corners_to_target(r, s, (w.cast_unsigned(), h.cast_unsigned()))
            } else {
                r.map(|v| v.saturating_mul(s))
            }
        };
        let (src, dst) = (scaled(src, read, rw, rh), scaled(dst, draw, dw, dh));
        if src[0] == src[2] || src[1] == src[3] || dst[0] == dst[2] || dst[1] == dst[3] {
            return;
        }
        // The destination rectangle, then the scissor box, in the draw
        // framebuffer's target pixels (rows from the top).
        let gl_to_target = |x0: i32, y0: i32, x1: i32, y1: i32| [x0, dh - y1, x1, dh - y0];
        let mut t = gl_to_target(dst[0].min(dst[2]), dst[1].min(dst[3]), dst[0].max(dst[2]), dst[1].max(dst[3]));
        let mut clip = |b: [i32; 4]| {
            t = [t[0].max(b[0]), t[1].max(b[1]), t[2].min(b[2]), t[3].min(b[3])];
        };
        clip([0, 0, dw, dh]);
        if state.scissor_test {
            let b = state.scissor.map(|v| v.saturating_mul(s));
            clip(gl_to_target(b[0], b[1], b[0].saturating_add(b[2]), b[1].saturating_add(b[3])));
        }
        if t[2] <= t[0] || t[3] <= t[1] {
            return;
        }
        // The draws batched so far reach the back buffer first: they are encoded ahead of the
        // blit in the same command encoder (one `queue.submit` for both, the same GPU order).
        let (mut enc, t0) = match self.encode_batch() {
            Some((enc, t0)) => (enc, Some(t0)),
            None => (self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default()), None),
        };
        let copy = (read != draw && !self.fbo_pass_forced())
            .then(|| blit_as_copy(&rt, rw, rh, &dt, dw, dh, src, dst, t, color, depth))
            .flatten();
        if let Some((from, to, size)) = copy {
            fn at(texture: &wgpu::Texture, [x, y]: [u32; 2]) -> wgpu::TexelCopyTextureInfo<'_> {
                wgpu::TexelCopyTextureInfo {
                    texture,
                    mip_level: 0,
                    origin: wgpu::Origin3d { x, y, z: 0 },
                    aspect: wgpu::TextureAspect::All,
                }
            }
            if color {
                enc.copy_texture_to_texture(at(&rt.color, from), at(&dt.color, to), size);
            }
            if depth {
                enc.copy_texture_to_texture(at(&rt.depth, from), at(&dt.depth, to), size);
            }
            self.stats.fbo_copies += 1;
        } else {
            self.fbo_blit_pass(&mut enc, read == draw, rt, rw, rh, &dt, dh, src, dst, &[t], color, depth);
            self.stats.fbo_draws += 1;
        }
        self.tracked_submit = true;
        self.queue_submit(enc);
        if let Some(t0) = t0 {
            self.stats.submit_ns += u64::try_from(t0.elapsed().as_nanos()).unwrap_or(u64::MAX);
        }
    }

    #[cfg(test)]
    fn fbo_pass_forced(&self) -> bool {
        self.fbos.force_pass
    }

    #[cfg(not(test))]
    #[allow(clippy::unused_self)]
    fn fbo_pass_forced(&self) -> bool {
        false
    }

    /// The nearest-texel pass of [`Self::fbo_blit`], encoded into `enc`: the destination pixels
    /// inside `t` (target pixels, rows from the top) take the source texel each maps to.
    #[allow(clippy::too_many_arguments)]
    fn fbo_blit_pass(
        &mut self,
        enc: &mut wgpu::CommandEncoder,
        same: bool,
        rt: Targets,
        rw: i32,
        rh: i32,
        dt: &Targets,
        dh: i32,
        src: [i32; 4],
        dst: [i32; 4],
        ts: &[[i32; 4]],
        color: bool,
        depth: bool,
    ) {
        // Reading and drawing the same framebuffer: the pass reads a copy.
        let rt = if same {
            let c = make_fbo_targets(&self.device, rw.cast_unsigned(), rh.cast_unsigned(), "framebuffer blit source");
            enc.copy_texture_to_texture(rt.color.as_image_copy(), c.color.as_image_copy(), rt.color.size());
            enc.copy_texture_to_texture(rt.depth.as_image_copy(), c.depth.as_image_copy(), rt.depth.size());
            c
        } else {
            rt
        };
        let f = |v: i32| v.to_f32_lossy();
        let uniform: [f32; 12] = [
            f(dst[0]),
            f(dst[1]),
            f(dst[2]),
            f(dst[3]),
            f(src[0]),
            f(src[1]),
            f(src[2]),
            f(src[3]),
            f(dh),
            f(rw),
            f(rh),
            0.0,
        ];
        let ub = self.fbo_blit_uniform(&uniform);
        let (pipeline, bgl) = self.fbo_pipeline(color, depth);
        // The bind group of the last source framebuffer is kept (the uniform buffer is the same);
        // a temporary copy of the source (`same`) gets its own.
        let kept = self
            .fbos
            .source_group
            .as_ref()
            .filter(|(c, d, _)| !same && *c == rt.color && *d == rt.depth)
            .map(|(.., g)| g.clone());
        let bg = kept.unwrap_or_else(|| {
            let src_color = rt.color.create_view(&wgpu::TextureViewDescriptor::default());
            let src_depth = rt.depth.create_view(&wgpu::TextureViewDescriptor::default());
            let g = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: None,
                layout: &bgl,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: ub.as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&src_color) },
                    wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&src_depth) },
                ],
            });
            if !same {
                self.fbos.source_group = Some((rt.color.clone(), rt.depth.clone(), g.clone()));
            }
            g
        });
        let dst_color = dt.color.create_view(&wgpu::TextureViewDescriptor::default());
        let dst_depth = dt.depth.create_view(&wgpu::TextureViewDescriptor::default());
        let keep = wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store };
        {
            let color_att = [Some(wgpu::RenderPassColorAttachment {
                view: &dst_color,
                depth_slice: None,
                resolve_target: None,
                ops: keep,
            })];
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("framebuffer blit"),
                color_attachments: if color { &color_att } else { &[] },
                depth_stencil_attachment: depth.then_some(wgpu::RenderPassDepthStencilAttachment {
                    view: &dst_depth,
                    depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&pipeline);
            pass.set_bind_group(0, &bg, &[]);
            for t in ts {
                pass.set_scissor_rect(
                    t[0].cast_unsigned(),
                    t[1].cast_unsigned(),
                    (t[2] - t[0]).cast_unsigned(),
                    (t[3] - t[1]).cast_unsigned(),
                );
                pass.draw(0..3, 0..1);
            }
        }
    }

    /// The one uniform buffer of every blit, holding `uniform`. It is written through the queue,
    /// so the write reaches the GPU before the command buffer this blit is submitted in and after
    /// the earlier ones; it is written only when its words differ from what it holds (a queue
    /// write makes a staging buffer each time), and command buffers held back for one submission
    /// that read the old words reach the GPU first.
    fn fbo_blit_uniform(&mut self, uniform: &[f32; 12]) -> wgpu::Buffer {
        let words = uniform.map(f32::to_bits);
        if let Some((buffer, held)) = &self.fbos.uniform
            && *held == words
        {
            return buffer.clone();
        }
        let buffer = match self.fbos.uniform.take() {
            Some((buffer, _)) => buffer,
            None => self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("framebuffer blit"),
                size: std::mem::size_of_val(uniform) as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
        };
        // Blits still waiting read the old rectangles: they go out before the write.
        self.flush_pending();
        self.queue.write_buffer(&buffer, 0, bytemuck::cast_slice(uniform));
        self.stats.fbo_uniform_writes += 1;
        self.fbos.uniform = Some((buffer.clone(), words));
        buffer
    }

    /// The colour and depth textures of framebuffer `read` when they are the size of the back
    /// buffer's targets and of their formats, so a restore can copy them tile by tile.
    pub(super) fn fbo_store_textures(&self, read: u32) -> Option<(wgpu::Texture, wgpu::Texture)> {
        let (rt, rw, rh) = self.fbo_targets(read)?;
        let (dt, dw, dh) = self.fbo_targets(0)?;
        let same =
            |a: &wgpu::Texture, b: &wgpu::Texture| a.format() == b.format() && a.sample_count() == b.sample_count();
        ((rw, rh) == (dw, dh) && same(&rt.color, &dt.color) && same(&rt.depth, &dt.depth))
            .then_some((rt.color, rt.depth))
    }

    /// Restores parts of the back buffer from framebuffer `read`, one to one: the colour inside
    /// each of `color` and the depth inside each of `depth` (rectangles `[x0, y0, x1, y1)` in
    /// target pixels, rows from the top). The draws batched so far are encoded ahead of it and
    /// submitted together with it. Colour is copied rectangle by rectangle; depth is copied whole
    /// when one rectangle covers it (wgpu copies a depth aspect only whole), else drawn by the
    /// blit pass with a scissor box per rectangle.
    pub(super) fn fbo_restore_rects(&mut self, read: u32, color: &[[i32; 4]], depth: &[[i32; 4]]) {
        if self.released {
            return;
        }
        let (Some((rt, rw, rh)), Some((dt, dw, dh))) = (self.fbo_targets(read), self.fbo_targets(0)) else { return };
        if (rw, rh) != (dw, dh) {
            return;
        }
        let (mut enc, t0) = match self.encode_batch() {
            Some((enc, t0)) => (enc, Some(t0)),
            None => (self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default()), None),
        };
        for r in color {
            let origin = wgpu::Origin3d { x: r[0].cast_unsigned(), y: r[1].cast_unsigned(), z: 0 };
            let size = wgpu::Extent3d {
                width: (r[2] - r[0]).cast_unsigned(),
                height: (r[3] - r[1]).cast_unsigned(),
                depth_or_array_layers: 1,
            };
            let at = |texture| wgpu::TexelCopyTextureInfo {
                texture,
                mip_level: 0,
                origin,
                aspect: wgpu::TextureAspect::All,
            };
            enc.copy_texture_to_texture(at(&rt.color), at(&dt.color), size);
        }
        if depth == [[0, 0, dw, dh]] {
            enc.copy_texture_to_texture(rt.depth.as_image_copy(), dt.depth.as_image_copy(), rt.depth.size());
        } else if !depth.is_empty() {
            let whole = [0, 0, dw, dh];
            self.fbo_blit_pass(&mut enc, false, rt, rw, rh, &dt, dh, whole, whole, depth, false, true);
        }
        self.tracked_submit = true;
        self.queue_submit(enc);
        if let Some(t0) = t0 {
            self.stats.submit_ns += u64::try_from(t0.elapsed().as_nanos()).unwrap_or(u64::MAX);
        }
    }
}

/// Port (speed): a blit that moves every texel one to one is a texture copy (no pass, no
/// uniform, no bind group). It is one when the rectangles have the same size, neither is
/// flipped, the source lies inside the read framebuffer and nothing of the destination is cut
/// by the draw framebuffer or the scissor box (`t`, the clipped destination, is all of it):
/// the pass would then give every destination pixel exactly its source texel. A depth copy
/// must be the whole texture (wgpu copies a depth aspect only whole), so with depth both
/// rectangles must cover their framebuffers. Anything else is drawn by the pass. The answer is
/// (source origin, destination origin, size), texture pixels from the top left.
#[allow(clippy::too_many_arguments)]
fn blit_as_copy(
    rt: &Targets,
    rw: i32,
    rh: i32,
    dt: &Targets,
    dw: i32,
    dh: i32,
    src: [i32; 4],
    dst: [i32; 4],
    t: [i32; 4],
    color: bool,
    depth: bool,
) -> Option<([u32; 2], [u32; 2], wgpu::Extent3d)> {
    let (w, h) = (src[2] - src[0], src[3] - src[1]);
    if w <= 0 || h <= 0 || dst[2] - dst[0] != w || dst[3] - dst[1] != h {
        return None;
    }
    if src[0] < 0 || src[1] < 0 || src[2] > rw || src[3] > rh {
        return None;
    }
    // The destination in target rows from the top, unclipped, must be what is drawn.
    if t != [dst[0], dh - dst[3], dst[2], dh - dst[1]] {
        return None;
    }
    let same_kind =
        |a: &wgpu::Texture, b: &wgpu::Texture| a.format() == b.format() && a.sample_count() == b.sample_count();
    if color && !same_kind(&rt.color, &dt.color) {
        return None;
    }
    if depth && (!same_kind(&rt.depth, &dt.depth) || src != [0, 0, rw, rh] || dst != [0, 0, dw, dh]) {
        return None;
    }
    let from = [src[0].cast_unsigned(), (rh - src[3]).cast_unsigned()];
    let to = [dst[0].cast_unsigned(), (dh - dst[3]).cast_unsigned()];
    Some((from, to, wgpu::Extent3d { width: w.cast_unsigned(), height: h.cast_unsigned(), depth_or_array_layers: 1 }))
}

#[cfg(test)]
mod tests;
