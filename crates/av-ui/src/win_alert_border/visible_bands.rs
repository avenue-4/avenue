//! Live-play shortcut for the alert border. The border cells are mostly empty: only a thin line of
//! each one shows, yet drawing the whole cells visits every empty pixel on every frame. This module
//! finds the part of each cell that shows anything and draws only that, with the same result.

use std::rc::Rc;

use av_iface::BufferInterface;
use framework::math::Rect;
use graphic::ct;

use super::WinAlertBorder;

/// How a border cell reaches its place: once, or repeated along an edge of the window.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Run {
    Corner,
    Across,
    Down,
}

/// The eight border cells in drawing order, as (column, row) of the image's 3×3 grid.
const CELLS: [(i32, i32, Run); 8] = [
    (0, 0, Run::Corner),
    (1, 0, Run::Across),
    (2, 0, Run::Corner),
    (0, 1, Run::Down),
    (2, 1, Run::Down),
    (0, 2, Run::Corner),
    (1, 2, Run::Across),
    (2, 2, Run::Corner),
];

/// The visible part of each cell of one image. It depends on the image's pixels and on whether the
/// paint blends, not on the window's size, which is applied afresh on every paint.
pub(super) struct VisibleBands {
    image: Rc<dyn BufferInterface>,
    change_counter: u32,
    cell: (i32, i32),
    blend: bool,
    /// One entry per [`CELLS`] item, relative to the cell; `None` when the cell shows nothing.
    bands: [Option<Rect>; 8],
}

impl VisibleBands {
    fn matches(&self, image: &Rc<dyn BufferInterface>, cell: (i32, i32), blend: bool) -> bool {
        std::ptr::addr_eq(Rc::as_ptr(&self.image), Rc::as_ptr(image))
            && self.change_counter == image.get_change_counter()
            && self.cell == cell
            && self.blend == blend
    }

    fn scan(image: &Rc<dyn BufferInterface>, cell: (i32, i32), blend: bool) -> VisibleBands {
        let (cw, ch) = cell;
        let color_type = image.get_color_type().color_type;
        let has_alpha = matches!(color_type, ct::ARGB8888 | ct::ARGB4444 | ct::ARGB1555);
        // A colour-keyed pixel is never written; a pixel with no alpha is not written when blending.
        let shows = |x: i32, y: i32| {
            let (x, y) = (x.cast_unsigned(), y.cast_unsigned());
            if image.is_pixel_transparent(x, y) {
                return false;
            }
            if !(blend && has_alpha) {
                return true;
            }
            image.convert_native_value_to_rgba(image.get_pixel(x, y)).is_none_or(|(_, _, _, a)| a != 0)
        };
        let bands = CELLS.map(|(col, row, run)| {
            let (x0, y0) = (col * cw, row * ch);
            let mut found: Option<Rect> = None;
            for y in 0..ch {
                for x in 0..cw {
                    if !shows(x0 + x, y0 + y) {
                        continue;
                    }
                    let b = found.get_or_insert(Rect { left: x, top: y, right: x + 1, bottom: y + 1 });
                    b.left = b.left.min(x);
                    b.right = b.right.max(x + 1);
                    b.bottom = y + 1;
                }
            }
            // A repeated cell keeps its whole length along the edge, so the repetition stays in step.
            found.map(|mut b| {
                match run {
                    Run::Across => (b.left, b.right) = (0, cw),
                    Run::Down => (b.top, b.bottom) = (0, ch),
                    Run::Corner => {}
                }
                b
            })
        });
        VisibleBands { image: image.clone(), change_counter: image.get_change_counter(), cell, blend, bands }
    }

    /// The draws for a window covering `dst`: (source rect, destination rect, how it repeats).
    fn draws(&self, dst: &Rect) -> impl Iterator<Item = (Rect, Rect, Run)> + '_ {
        let (cw, ch) = self.cell;
        let dst = *dst;
        CELLS.iter().zip(self.bands).filter_map(move |(&(col, row, run), band)| {
            let band = band?;
            let (left, right) = match col {
                0 => (dst.left, dst.left + cw),
                1 => (dst.left + cw, dst.right - cw),
                _ => (dst.right - cw, dst.right),
            };
            let (top, bottom) = match row {
                0 => (dst.top, dst.top + ch),
                1 => (dst.top + ch, dst.bottom - ch),
                _ => (dst.bottom - ch, dst.bottom),
            };
            let src = Rect {
                left: col * cw + band.left,
                top: row * ch + band.top,
                right: col * cw + band.right,
                bottom: row * ch + band.bottom,
            };
            let (x, y) = (left + band.left, top + band.top);
            let to = match run {
                Run::Across if left >= right => return None,
                Run::Down if top >= bottom => return None,
                Run::Across => Rect { left, top: y, right, bottom: top + band.bottom },
                Run::Down => Rect { left: x, top, right: left + band.right, bottom },
                Run::Corner => Rect { left: x, top: y, right: left + band.right, bottom: top + band.bottom },
            };
            Some((src, to, run))
        })
    }
}

impl WinAlertBorder {
    /// Draws the same border as [`super::blt_edge`], visiting only the visible part of each cell.
    /// The cases whose tiling rules differ (a filled centre, one-pixel cells, a window starting
    /// off the buffer) take the full draw.
    pub(super) fn blt_edge_visible(
        &self,
        dst: &Rc<dyn av_win::draw::BufferInterface>,
        src: &Rc<dyn BufferInterface>,
        src_rect: &Rect,
        dst_rect: &Rect,
        center: bool,
    ) {
        let cell = (src_rect.right, src_rect.bottom);
        let plain = !center
            && src_rect.left == 0
            && src_rect.top == 0
            && cell.0 > 1
            && cell.1 > 1
            && dst_rect.left >= 0
            && dst_rect.top >= 0;
        let Some(graphic_dst) = dst.graphic_buffer().filter(|_| plain) else {
            return super::blt_edge(dst, src, src_rect, dst_rect, center);
        };
        let flags = self.base.flags();
        let blend = flags & av_win::flags::ALPHA_BLEND != 0 && flags & av_win::flags::PRIVATE_BUFFER == 0;
        let mut cached = self.visible_bands.borrow_mut();
        if !cached.as_ref().is_some_and(|c| c.matches(src, cell, blend)) {
            *cached = None;
        }
        let bands = cached.get_or_insert_with(|| VisibleBands::scan(src, cell, blend));
        for (from, to, run) in bands.draws(dst_rect) {
            if run == Run::Corner {
                graphic_dst.blt(&**src, &from, &to, None);
            } else {
                graphic::blt::draw_extra::draw_blt_tiled(&*graphic_dst, &**src, &from, &to, 0, 0, None);
            }
            // Drawn past the wrapper's damage report: on the screen the frame path must still upload it and clear
            // it again under the 3D view once the border goes away.
            av_win::graphic_bind::note_direct_write(&**dst, &to);
        }
    }
}

#[cfg(test)]
mod tests;
