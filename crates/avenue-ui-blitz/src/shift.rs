//! A scene painter that moves everything drawn through it.
//!
//! Blitz paints a document from its top left corner. To repaint only a part of the picture, the document is
//! painted through this wrapper into a small target, moved so that the part's corner lands on the target's.

use std::sync::Arc;

use anyrender::filters::Filter;
use anyrender::{
    AntiAliasing, BoxShadowKind, Glyph, MaskMode, NonUniformRoundedRect, NormalizedCoord, PaintRef, PaintScene,
    RenderContext, ResourceId,
};
use kurbo::{Affine, Rect, Shape, Stroke, Vec2};
use peniko::{BlendMode, Color, Fill, FontData, StyleRef};

/// Paints into `scene`, translated by `shift` (in the target's pixels). What lies wholly outside `view` (the target's
/// own box) is not sent to the scene at all: a repaint of a small box skips the rest of the document.
pub struct Shifted<'s, S: PaintScene> {
    pub scene: &'s mut S,
    pub shift: Affine,
    pub view: Rect,
}

impl<S: PaintScene> Shifted<'_, S> {
    /// Whether a shape (grown by `grow` before the transform) can touch the target.
    fn reaches(&self, transform: Affine, shape: &impl Shape, grow: f64) -> bool {
        let bounds = (self.shift * transform).transform_rect_bbox(shape.bounding_box().inflate(grow, grow));
        let overlap = bounds.intersect(self.view);
        // A box with a NaN side is drawn rather than guessed at.
        overlap.width() >= 0.0 && overlap.height() >= 0.0 || bounds.width().is_nan() || bounds.height().is_nan()
    }
}

impl<S: PaintScene> RenderContext for Shifted<'_, S> {
    fn try_register_custom_resource(
        &mut self,
        resource: Box<dyn std::any::Any>,
    ) -> Result<ResourceId, anyrender::RegisterResourceError> {
        self.scene.try_register_custom_resource(resource)
    }

    fn unregister_resource(&mut self, resource_id: ResourceId) {
        self.scene.unregister_resource(resource_id);
    }

    fn renderer_specific_context(&self) -> Option<Box<dyn std::any::Any>> {
        self.scene.renderer_specific_context()
    }
}

impl<S: PaintScene> PaintScene for Shifted<'_, S> {
    fn reset(&mut self) {
        self.scene.reset();
    }

    fn push_layer(
        &mut self,
        fill: Fill,
        blend: impl Into<BlendMode>,
        alpha: f32,
        transform: Affine,
        clip: &impl Shape,
        filter: Option<Arc<Filter>>,
        backdrop_filter: Option<Arc<Filter>>,
    ) {
        self.scene.push_layer(fill, blend, alpha, self.shift * transform, clip, filter, backdrop_filter);
    }

    fn push_clip_layer(&mut self, fill: Fill, transform: Affine, clip: &impl Shape) {
        self.scene.push_clip_layer(fill, self.shift * transform, clip);
    }

    fn push_mask_layer(&mut self, fill: Fill, mode: MaskMode, transform: Affine, clip: &impl Shape) {
        self.scene.push_mask_layer(fill, mode, self.shift * transform, clip);
    }

    fn pop_layer(&mut self) {
        self.scene.pop_layer();
    }

    fn stroke<'a>(
        &mut self,
        style: &Stroke,
        transform: Affine,
        brush: impl Into<PaintRef<'a>>,
        brush_transform: Option<Affine>,
        shape: &impl Shape,
        anti_aliasing: AntiAliasing,
    ) {
        if !self.reaches(transform, shape, style.width * style.miter_limit.max(1.0)) {
            return;
        }
        self.scene.stroke(style, self.shift * transform, brush, brush_transform, shape, anti_aliasing);
    }

    fn fill<'a>(
        &mut self,
        style: Fill,
        transform: Affine,
        brush: impl Into<PaintRef<'a>>,
        brush_transform: Option<Affine>,
        shape: &impl Shape,
        anti_aliasing: AntiAliasing,
    ) {
        if !self.reaches(transform, shape, 1.0) {
            return;
        }
        self.scene.fill(style, self.shift * transform, brush, brush_transform, shape, anti_aliasing);
    }

    fn draw_glyphs<'a, 's: 'a>(
        &'s mut self,
        font: &'a FontData,
        font_size: f32,
        hint: bool,
        normalized_coords: &'a [NormalizedCoord],
        embolden: Vec2,
        style: impl Into<StyleRef<'a>>,
        brush: impl Into<PaintRef<'a>>,
        brush_alpha: f32,
        transform: Affine,
        glyph_transform: Option<Affine>,
        glyphs: impl Iterator<Item = Glyph> + Clone,
        anti_aliasing: AntiAliasing,
    ) {
        self.scene.draw_glyphs(
            font,
            font_size,
            hint,
            normalized_coords,
            embolden,
            style,
            brush,
            brush_alpha,
            self.shift * transform,
            glyph_transform,
            glyphs,
            anti_aliasing,
        );
    }

    fn draw_box_shadow(
        &mut self,
        transform: Affine,
        box_shape: &NonUniformRoundedRect,
        offset: Vec2,
        spread: f64,
        std_dev: f64,
        color: Color,
        kind: BoxShadowKind,
    ) {
        let reach = spread.abs() + 3.0 * std_dev + offset.x.abs().max(offset.y.abs());
        if !self.reaches(transform, &box_shape.rect, reach + 1.0) {
            return;
        }
        self.scene.draw_box_shadow(self.shift * transform, box_shape, offset, spread, std_dev, color, kind);
    }
}
