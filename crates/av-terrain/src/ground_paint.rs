//! Flat shapes painted on the city's ground. Render only: nothing here touches the simulation or the save.
//!
//! The host lays each shape on the terrain ([`drape_for_terrain`]) and hands the whole set over with [`set_shapes`].
//! The static land overlay manager draws the set after the game's decals and before its shadows, so shadows fall on
//! the paint. With no shapes nothing is drawn and no draw state is touched.
//!
//! The paint is kept in layers ([`GroundPaintLayer`]): the mods' shapes, the mods' data views (grid overlays, never
//! drawn in thumbnails or read-back frames), and the region border layer, the dashed line a mod draws along the open
//! city's border ([`region_border_dashes_of`], [`set_region_border`]). The border layer ([`GroundPaintLayer::is_region_border`]) is drawn on top and only while the open city is drawn against its
//! neighbours ([`crate::horizon_rules::city_backdrop`]), never in thumbnails or read-back frames. [`set_shapes`],
//! [`clear`], [`is_empty`] and [`stats`] are the mods' layer; [`set_layer`] and [`layer_stats`] reach any layer.
//!
//! The store is thread-local: set and draw on the same (main) thread. It outlives the city, so the host calls
//! [`clear`] when a city closes. A shape is not re-draped by itself when the terrain under it changes.

pub mod drape;

pub use drape::{InputTri, InputVertex, MAX_DRAPED_VERTICES, PaintVertex, TerrainHeights, UvMap, drape_triangles};

use crate::overlay_manager::OverlayDrawContext;
use crate::terrain_selection_view::PackedRenderState;
use av_api::services::ctx;
use av_iface::{PersistResourceKey, TerrainInterface, TextureBindingRef};
use framework::cast::*;
use std::cell::RefCell;
use std::rc::Rc;

/// The depth offset of the paint, the same as the game's decals.
const DEPTH_OFFSET: i32 = 2;
/// The most vertices of one draw call: whole triangles within the driver's vertex buffer of 32768.
const MAX_VERTICES_PER_DRAW: usize = 32_766;
/// Texture wrap mode: repeat.
const WRAP_REPEAT: i32 = 3;

/// A shape already laid on the terrain.
#[derive(Clone, PartialEq, Debug)]
pub struct DrapedShape {
    /// The mod that owns the shape.
    pub mod_id: String,
    /// The shape's id among that mod's shapes.
    pub shape_id: u32,
    /// The draw order: a higher value is drawn on top. Equal values are drawn by mod id, then shape id.
    pub order: i32,
    /// The type, group and instance of a ground texture among the game's resources; `None`, or a texture that cannot
    /// be found, paints the vertex colours alone.
    pub texture: Option<(u32, u32, u32)>,
    /// A triangle list.
    pub vertices: Vec<PaintVertex>,
}

/// What is being painted.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct GroundPaintStats {
    pub shapes: usize,
    pub triangles: usize,
}

struct Stored {
    shape: DrapedShape,
    binding: Option<Rc<TextureBindingRef>>,
}

/// A layer of paint. Layers are drawn in this order, each over the one before.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum GroundPaintLayer {
    /// The shapes the mods paint.
    Mods,
    /// The mods' data views (grid overlays), drawn only in the live view: never in thumbnails, saved images or
    /// read-back frames.
    GridOverlays,
    /// The dashed line along the open city's border, drawn only while the city is drawn against its neighbours.
    RegionBorder,
}

impl GroundPaintLayer {
    /// Every layer, in draw order.
    pub const ALL: [GroundPaintLayer; 3] =
        [GroundPaintLayer::Mods, GroundPaintLayer::GridOverlays, GroundPaintLayer::RegionBorder];

    fn index(self) -> usize {
        self as usize
    }

    /// Whether the layer is the region border: drawn only while the open city is drawn against its neighbours.
    #[must_use]
    pub const fn is_region_border(self) -> bool {
        matches!(self, GroundPaintLayer::RegionBorder)
    }

    /// Whether the layer is drawn now.
    fn drawn(self) -> bool {
        use framework::extension::render_scope::{in_readback, in_thumbnail};
        match self {
            GroundPaintLayer::Mods => true,
            GroundPaintLayer::GridOverlays => !in_thumbnail() && !in_readback(),
            GroundPaintLayer::RegionBorder => crate::horizon_rules::city_backdrop(),
        }
    }
}

thread_local! {
    /// Each layer's shapes in draw order. Shared so a draw holds no borrow while it calls the draw context.
    static SHAPES: [RefCell<Rc<Vec<Stored>>>; 3] = std::array::from_fn(|_| RefCell::new(Rc::new(Vec::new())));
}

fn shapes_of(layer: GroundPaintLayer) -> Rc<Vec<Stored>> {
    SHAPES.with(|s| s[layer.index()].borrow().clone())
}

fn shapes() -> Rc<Vec<Stored>> {
    shapes_of(GroundPaintLayer::Mods)
}

/// Replaces a layer's stored set and asks the renderer to redraw the cached static view, where the paint lives.
fn replace(layer: GroundPaintLayer, stored: Vec<Stored>) {
    let old = SHAPES.with(|s| s[layer.index()].replace(Rc::new(stored)));
    drop(old);
    if let Some(renderer) = ctx().try_renderer() {
        renderer.force_full_redraw();
    }
}

/// Replaces every shape the mods paint. Shapes without a whole triangle are left out. Handing over the set already
/// painted does nothing.
pub fn set_shapes(new: Vec<DrapedShape>) {
    set_layer(GroundPaintLayer::Mods, new);
}

/// Replaces every shape of `layer`. Shapes without a whole triangle are left out. Handing over the set already
/// painted does nothing.
pub fn set_layer(layer: GroundPaintLayer, mut new: Vec<DrapedShape>) {
    new.retain_mut(|s| {
        s.vertices.truncate(s.vertices.len() / 3 * 3);
        !s.vertices.is_empty()
    });
    new.sort_by(|a, b| (a.order, &a.mod_id, a.shape_id).cmp(&(b.order, &b.mod_id, b.shape_id)));
    if shapes_of(layer).iter().map(|s| &s.shape).eq(new.iter()) {
        return;
    }
    let factory =
        new.iter().any(|s| s.texture.is_some()).then(|| ctx().try_texture_binding_factory_service()).flatten();
    let stored = new
        .into_iter()
        .map(|shape| {
            let binding = shape.texture.and_then(|(type_id, group_id, instance_id)| {
                factory.as_ref()?.get_binding_by_key(&PersistResourceKey { type_id, group_id, instance_id })
            });
            Stored { shape, binding }
        })
        .collect();
    replace(layer, stored);
}

/// Removes every shape the mods paint.
pub fn clear() {
    clear_layer(GroundPaintLayer::Mods);
}

/// Removes every shape of `layer`.
pub fn clear_layer(layer: GroundPaintLayer) {
    if !shapes_of(layer).is_empty() {
        replace(layer, Vec::new());
    }
}

/// Whether the mods paint nothing.
pub fn is_empty() -> bool {
    shapes().is_empty()
}

/// How many shapes and triangles the mods paint.
pub fn stats() -> GroundPaintStats {
    layer_stats(GroundPaintLayer::Mods)
}

/// How many shapes and triangles `layer` holds.
pub fn layer_stats(layer: GroundPaintLayer) -> GroundPaintStats {
    let shapes = shapes_of(layer);
    GroundPaintStats { shapes: shapes.len(), triangles: shapes.iter().map(|s| s.shape.vertices.len() / 3).sum() }
}

/// The vertices `layer` draws now, in draw order; none while the layer is not drawn (see [`GroundPaintLayer`]).
pub fn layer_vertices(layer: GroundPaintLayer) -> Vec<PaintVertex> {
    if !layer.drawn() {
        return Vec::new();
    }
    shapes_of(layer).iter().flat_map(|s| s.shape.vertices.iter().copied()).collect()
}

/// The pixels one 16 m cell spans across the screen at each zoom of the city view, closest last.
const CELL_PIXELS_PER_ZOOM: [f32; 5] = [8.0, 16.0, 32.0, 73.0, 146.0];
/// The metres one cell spans across the screen: its diagonal, as the isometric views show it.
const CELL_SCREEN_SPAN_M: f32 = 16.0 * std::f32::consts::SQRT_2;

/// How the open city's border is dashed.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct DashStyle {
    /// The length of each dash, metres.
    pub on_m: f32,
    /// The gap after each dash, metres.
    pub off_m: f32,
    /// The width of the line, metres, inside the city from its edge.
    pub width_m: f32,
    /// Red, green, blue and alpha.
    pub rgba: [u8; 4],
}

impl DashStyle {
    /// The line's width on screen, pixels.
    pub const WIDTH_PX: f32 = 3.0;
    /// The narrowest the line gets on the ground, metres (close zooms), so it never thins to a hairline.
    pub const MIN_WIDTH_M: f32 = 3.0;
    /// The widest the line gets on the ground, metres (far zooms), so it never covers the edge lots, unless it would
    /// then be narrower on screen than [`Self::MIN_WIDTH_PX`].
    pub const MAX_WIDTH_M: f32 = 4.5;
    /// The narrowest the line gets on screen, pixels (the farthest views), so it never breaks up into a hairline.
    pub const MIN_WIDTH_PX: f32 = 2.0;

    /// The style for a view showing `metres_per_pixel` of ground per screen pixel: 16 m dashes with 16 m gaps,
    /// [`Self::WIDTH_PX`] wide within [`Self::MIN_WIDTH_M`]..=[`Self::MAX_WIDTH_M`], and past that cap still
    /// [`Self::MIN_WIDTH_PX`] wide on screen (the width grows on with the metres a pixel shows, with no step), in a
    /// translucent amber.
    #[must_use]
    pub fn for_metres_per_pixel(metres_per_pixel: f32) -> DashStyle {
        let width = (Self::WIDTH_PX * metres_per_pixel)
            .clamp(Self::MIN_WIDTH_M, Self::MAX_WIDTH_M)
            .max(Self::MIN_WIDTH_PX * metres_per_pixel);
        let width_m = if width.is_finite() { width } else { Self::MAX_WIDTH_M };
        DashStyle { on_m: 16.0, off_m: 16.0, width_m, rgba: [0xE0, 0xB0, 0x40, 178] }
    }

    /// The style for city view zoom `zoom` (0 farthest .. 4 closest; out of range is taken as the nearest end).
    #[must_use]
    pub fn for_zoom(zoom: i32) -> DashStyle {
        let pixels = CELL_PIXELS_PER_ZOOM[usize::try_from(zoom).unwrap_or(0).min(CELL_PIXELS_PER_ZOOM.len() - 1)];
        DashStyle::for_metres_per_pixel(CELL_SCREEN_SPAN_M / pixels)
    }
}

/// The flat rectangles of the border line of a city `city_size_m` metres along X and Z: along each edge, inside the
/// city, a strip `style.width_m` wide cut into dashes `style.on_m` long with `style.off_m` gaps, counted from the
/// corner at the edge's smaller coordinate. The north and south strips run the whole width; the west and east ones
/// stop at those strips, so no corner is painted twice.
#[must_use]
pub fn region_border_rects(city_size_m: [f32; 2], style: DashStyle) -> Vec<[f32; 4]> {
    let [w, d] = city_size_m;
    let width = style.width_m.min(w * 0.5).min(d * 0.5);
    let period = style.on_m + style.off_m;
    if !(width > 0.0 && style.on_m > 0.0 && period > 0.0 && w.is_finite() && d.is_finite()) {
        return Vec::new();
    }
    // The dashes along `0..len`, clipped to `from..to`.
    let dashes = |len: f32, from: f32, to: f32| {
        let count = (len / period).ceil().trunc_sat::<u32>();
        (0..count).filter_map(move |k| {
            let start = (k.to_f32_lossy() * period).max(from);
            let end = (k.to_f32_lossy() * period + style.on_m).min(to);
            (end > start).then_some((start, end))
        })
    };
    let mut rects = Vec::new();
    for (x0, x1) in dashes(w, 0.0, w) {
        rects.push([x0, 0.0, x1, width]);
        rects.push([x0, d - width, x1, d]);
    }
    for (z0, z1) in dashes(d, width, d - width) {
        rects.push([0.0, z0, width, z1]);
        rects.push([w - width, z0, w, z1]);
    }
    rects
}

/// Replaces the region border layer with `shapes`, every one stored under `owner` (whatever owner it carried).
pub fn set_region_border(owner: &str, mut shapes: Vec<DrapedShape>) {
    for shape in &mut shapes {
        owner.clone_into(&mut shape.mod_id);
    }
    set_layer(GroundPaintLayer::RegionBorder, shapes);
}

/// The owner of the region border layer's shapes; `None` while the layer is empty.
#[must_use]
pub fn region_border_owner() -> Option<String> {
    shapes_of(GroundPaintLayer::RegionBorder).first().map(|s| s.shape.mod_id.clone())
}

/// The border line of a city `city_size_m` metres along X and Z ([`region_border_rects`]) laid on `terrain`, as the
/// one shape of the [`GroundPaintLayer::RegionBorder`] layer stored under `owner`; empty when nothing could be laid.
#[must_use]
pub fn region_border_dashes_of(
    owner: &str,
    terrain: &dyn TerrainHeights,
    city_size_m: [f32; 2],
    style: DashStyle,
) -> Vec<DrapedShape> {
    let vertex = |x: f32, z: f32| InputVertex { x, z, rgba: style.rgba };
    let triangles: Vec<InputTri> = region_border_rects(city_size_m, style)
        .into_iter()
        .flat_map(|[x0, z0, x1, z1]| {
            [
                InputTri { vertices: [vertex(x0, z0), vertex(x0, z1), vertex(x1, z1)], uv: UvMap::default() },
                InputTri { vertices: [vertex(x0, z0), vertex(x1, z1), vertex(x1, z0)], uv: UvMap::default() },
            ]
        })
        .collect();
    let vertices = drape_triangles(terrain, &triangles);
    if vertices.is_empty() {
        return Vec::new();
    }
    vec![DrapedShape { mod_id: owner.into(), shape_id: 0, order: 0, texture: None, vertices }]
}

/// The game's terrain as the drawn surface.
pub struct TerrainSurface<'a>(pub &'a dyn TerrainInterface);

impl TerrainHeights for TerrainSurface<'_> {
    fn cell_count(&self) -> (i32, i32) {
        (self.0.cell_count_x(), self.0.cell_count_z())
    }
    fn cell_size(&self) -> f32 {
        self.0.cell_width()
    }
    fn corner_altitude(&self, vx: i32, vz: i32) -> f32 {
        self.0.get_altitude_at_vertex(vx, vz)
    }
    /// The split the terrain mesh is drawn with, including the cells the adaptive split community fix turns.
    fn is_diagonal_flipped(&self, cx: i32, cz: i32) -> bool {
        self.0.is_triangulation_flipped(cx.cast_unsigned(), cz.cast_unsigned())
    }
}

/// [`drape_triangles`] over the game's terrain.
pub fn drape_for_terrain(terrain: &dyn TerrainInterface, triangles: &[InputTri]) -> Vec<PaintVertex> {
    drape_triangles(&TerrainSurface(terrain), triangles)
}

/// The decals' alpha-blend state: depth test without depth writes, source-alpha blending, one modulated texture.
fn render_state() -> PackedRenderState {
    let mut p = ::av_scene3d::packed_render_state::PackedRenderStateBits::default();
    p.pack_render_state(true, false, true, false, true, 1, false, 3, 4, 5, -1, -1.0, 1, -1);
    PackedRenderState { state: p.state, mask: p.mask }
}

/// Draws the painted shapes in order. The model-view transform must be the world's, and the caller restores the depth
/// offset.
pub(crate) fn draw(dc: &dyn OverlayDrawContext) {
    let layers: Vec<Rc<Vec<Stored>>> =
        GroundPaintLayer::ALL.into_iter().filter(|l| l.drawn()).map(shapes_of).filter(|s| !s.is_empty()).collect();
    if layers.is_empty() {
        return;
    }
    dc.set_depth_offset(DEPTH_OFFSET);
    dc.set_render_state(&render_state());
    dc.enable_vertex_colors(true, true);
    for s in layers.iter().flat_map(|l| l.iter()) {
        match &s.binding {
            Some(binding) => {
                dc.enable_texture_state_flag(true, 0);
                dc.set_terrain_texture(Some(binding), 0, 0);
                dc.set_tex_filtering(1, 7, 0);
                dc.set_tex_wrap_modes(WRAP_REPEAT, WRAP_REPEAT, 0);
            }
            None => dc.enable_texture_state_flag(false, 0),
        }
        for chunk in s.shape.vertices.chunks(MAX_VERTICES_PER_DRAW) {
            dc.draw_paint_triangles(chunk);
        }
    }
    dc.enable_texture_state_flag(true, 0);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shape(mod_id: &str, shape_id: u32, order: i32, vertices: usize) -> DrapedShape {
        DrapedShape {
            mod_id: mod_id.into(),
            shape_id,
            order,
            texture: None,
            vertices: vec![PaintVertex::default(); vertices],
        }
    }

    #[test]
    fn shapes_are_stored_in_draw_order_and_counted() {
        assert!(is_empty());
        assert_eq!(stats(), GroundPaintStats::default());
        set_shapes(vec![
            shape("b", 1, 0, 3),
            shape("a", 2, 5, 6),
            shape("a", 9, 0, 7),
            shape("a", 3, 0, 3),
            shape("a", 4, -1, 2),
        ]);
        let order: Vec<(String, u32)> = shapes().iter().map(|s| (s.shape.mod_id.clone(), s.shape.shape_id)).collect();
        assert_eq!(order, [("a".into(), 3), ("a".into(), 9), ("b".into(), 1), ("a".into(), 2)]);
        // The shape with two vertices is gone and the seventh vertex of the other is cut off.
        assert_eq!(stats(), GroundPaintStats { shapes: 4, triangles: 6 });
        clear();
        assert!(is_empty());
    }

    struct Terrain;
    impl av_iface::Object for Terrain {}
    impl av_iface::FakeTerrainMapInterface for Terrain {
        fn cell_width(&self) -> f32 {
            16.0
        }
        fn cell_count_x(&self) -> i32 {
            1
        }
        fn cell_count_z(&self) -> i32 {
            1
        }
        fn get_altitude_at_vertex(&self, x: i32, z: i32) -> f32 {
            if x == 1 && z == 0 { 8.0 } else { 0.0 }
        }
    }
    impl av_iface::FakeTerrainInterface for Terrain {
        fn is_triangulation_flipped(&self, _: u32, _: u32) -> bool {
            true
        }
    }

    /// A flat city `cells` x `cells` cells at altitude 100.
    struct Flat(i32);
    impl TerrainHeights for Flat {
        fn cell_count(&self) -> (i32, i32) {
            (self.0, self.0)
        }
        fn cell_size(&self) -> f32 {
            16.0
        }
        fn corner_altitude(&self, _: i32, _: i32) -> f32 {
            100.0
        }
        fn is_diagonal_flipped(&self, cx: i32, cz: i32) -> bool {
            (cx + cz) % 2 == 0
        }
    }

    /// How many of the draped triangles cover the point (x, z) of the map.
    fn coverage(vertices: &[PaintVertex], x: f32, z: f32) -> usize {
        let side = |a: &PaintVertex, b: &PaintVertex| (b.x - a.x) * (z - a.z) - (b.z - a.z) * (x - a.x);
        vertices
            .chunks_exact(3)
            .filter(|t| {
                let s = [side(&t[0], &t[1]), side(&t[1], &t[2]), side(&t[2], &t[0])];
                s.iter().all(|&v| v >= 0.0) || s.iter().all(|&v| v <= 0.0)
            })
            .count()
    }

    /// Behaviour: at every zoom the border line runs round the whole city inside its edge: every point of each edge's
    /// strip lies under exactly one dash triangle in the first 16 m of each 32 m and under none in the gap, the
    /// corners included; the strip is three screen pixels wide, never narrower than 3 m nor wider than 4.5 m but where
    /// that would leave it under two pixels, nothing lies outside the city or off the ground, and the colour is the
    /// translucent amber.
    /// Why: the line marks where the open city ends among the drawn neighbours; a gap, a doubled (darker) corner or
    /// a strip spilling onto the neighbour's ground would misplace the border.
    #[test]
    fn dashes_cover_perimeter_at_every_zoom() {
        let size = 256.0;
        let terrain = Flat(16);
        for zoom in -1..=6 {
            let style = DashStyle::for_zoom(zoom);
            let floor = DashStyle::MIN_WIDTH_PX * CELL_SCREEN_SPAN_M / CELL_PIXELS_PER_ZOOM[0];
            assert!(
                (DashStyle::MIN_WIDTH_M..=DashStyle::MAX_WIDTH_M.max(floor)).contains(&style.width_m),
                "zoom {zoom}"
            );
            let shapes = region_border_dashes_of("test_border", &terrain, [size, size], style);
            assert_eq!(shapes.len(), 1);
            let v = &shapes[0].vertices;
            let amber = u32::from_le_bytes([0xE0, 0xB0, 0x40, 178]);
            assert!(v.iter().all(|p| p.diffuse == amber && p.y == 100.0), "zoom {zoom}");
            assert!(v.iter().all(|p| (0.0..=size).contains(&p.x) && (0.0..=size).contains(&p.z)), "zoom {zoom}");
            let w = style.width_m;
            // Off every cut line: the sample points never lie on a triangle edge.
            let inner = [0.27 * w, 0.51 * w, 0.73 * w];
            for step in 0..512 {
                let along = 0.5 * f32::from(u16::try_from(step).unwrap()) + 0.2371;
                let phase = along % 32.0;
                let want = if (0.2..15.8).contains(&phase) {
                    1
                } else if (16.2..31.8).contains(&phase) {
                    0
                } else {
                    continue;
                };
                for &i in &inner {
                    // South and north strips, then west and east (inside the corners only the north/south dash).
                    for (x, z) in [(along, i), (along, size - i)] {
                        assert_eq!(coverage(v, x, z), want, "zoom {zoom} at ({x}, {z})");
                    }
                    if along > w + 0.2 && along < size - w - 0.2 {
                        for (x, z) in [(i, along), (size - i, along)] {
                            assert_eq!(coverage(v, x, z), want, "zoom {zoom} at ({x}, {z})");
                        }
                    }
                }
                let x = along.clamp(w + 1.0, size - w - 1.0);
                assert_eq!(coverage(v, x, w + 1.0), 0, "zoom {zoom}: nothing past the strip at ({x}, {})", w + 1.0);
            }
        }
        let far = DashStyle::for_zoom(0);
        let close = DashStyle::for_zoom(4);
        let far_px = CELL_SCREEN_SPAN_M / CELL_PIXELS_PER_ZOOM[0];
        assert_eq!((far.width_m, close.width_m), (DashStyle::MIN_WIDTH_PX * far_px, DashStyle::MIN_WIDTH_M));
        assert!(region_border_dashes_of("test_border", &terrain, [0.0, size], far).is_empty());
    }

    /// Behaviour: however far the camera is, the border line stays at least [`DashStyle::MIN_WIDTH_PX`] wide on
    /// screen: past the ground cap it widens with the metres a pixel shows, continuously (no step as the camera
    /// zooms), and close up it keeps its three pixels within the ground bounds.
    /// Why: capped at 4.5 m on the ground it thinned to about a pixel and a half at the farthest zoom and below, a
    /// broken, flickering hairline.
    #[test]
    fn border_keeps_a_minimum_screen_width_when_far() {
        for mpp in [1.0f32, 1.5, 2.0, 2.25, 2.83, 4.0, 8.0, 20.0] {
            let px = DashStyle::for_metres_per_pixel(mpp).width_m / mpp;
            assert!(px >= DashStyle::MIN_WIDTH_PX - 1e-4, "{mpp} m/px: {px} px");
            assert!(px <= DashStyle::WIDTH_PX + 1e-4 || mpp < 1.0, "{mpp} m/px: {px} px");
        }
        assert!(DashStyle::for_zoom(0).width_m / (CELL_SCREEN_SPAN_M / 8.0) >= DashStyle::MIN_WIDTH_PX - 1e-4);
        let mut last = DashStyle::for_metres_per_pixel(0.5).width_m;
        for step in 1..=400u16 {
            let mpp = 0.5 + 0.05 * f32::from(step);
            let w = DashStyle::for_metres_per_pixel(mpp).width_m;
            assert!(w >= last && w - last <= 3.0 * 0.05 + 1e-4, "no step at {mpp} m/px: {last} -> {w}");
            last = w;
        }
    }

    /// Behaviour: the mods' paint and the border line are separate layers: setting or clearing one leaves the other;
    /// the border layer is drawn only while the backdrop rule is on and never inside a thumbnail.
    /// Why: the mods' paint follows the mods' own edits, the border follows the region view; neither may wipe the
    /// other, and thumbnails must look as the original's.
    #[test]
    fn border_layer_is_kept_apart_and_drawn_only_while_active() {
        let _rules = crate::horizon_rules::test_lock::hold();
        let border = region_border_dashes_of("test_border", &Flat(4), [64.0, 64.0], DashStyle::for_zoom(2));
        set_layer(GroundPaintLayer::RegionBorder, border);
        set_shapes(vec![shape("a", 1, 0, 3)]);
        assert_eq!(stats(), GroundPaintStats { shapes: 1, triangles: 1 });
        assert_eq!(layer_stats(GroundPaintLayer::RegionBorder).shapes, 1);
        clear();
        assert!(is_empty());
        assert_eq!(layer_stats(GroundPaintLayer::RegionBorder).shapes, 1, "clearing the mods' paint keeps the border");
        assert!(!GroundPaintLayer::RegionBorder.drawn(), "the horizon is inactive in unit tests");
        drop(_rules);
        {
            let _live = framework::clock::deterministic_on_this_thread(false);
            let _on = crate::horizon_rules::test_lock::publish(framework::extension::rules::RuleSet {
                city_backdrop: true,
                ..Default::default()
            });
            assert!(GroundPaintLayer::RegionBorder.drawn());
            let _thumbnail = framework::extension::render_scope::ThumbnailScope::enter();
            assert!(!GroundPaintLayer::RegionBorder.drawn());
        }
        clear_layer(GroundPaintLayer::RegionBorder);
        assert_eq!(layer_stats(GroundPaintLayer::RegionBorder), GroundPaintStats::default());
    }

    /// Behaviour: any owner can draw the region border: [`set_region_border`] stores the shapes under the owner and
    /// [`region_border_dashes_of`] lays them under it. The layer is the region border
    /// ([`GroundPaintLayer::is_region_border`]) and is drawn when the `city_backdrop` rule is on, but never inside a
    /// thumbnail; the original rules leave it hidden.
    /// Why: the border is a layer a mod registers, and the engine names no mod.
    #[test]
    fn any_owner_draws_the_region_border_under_the_backdrop_rule() {
        use framework::extension::rules::RuleSet;
        let style = DashStyle::for_zoom(2);
        let border = region_border_dashes_of("any_border", &Flat(4), [64.0, 64.0], style);
        assert_eq!(border.len(), 1);
        assert_eq!(border[0].mod_id, "any_border");
        assert!(GroundPaintLayer::RegionBorder.is_region_border());
        assert!(!GroundPaintLayer::Mods.is_region_border());
        set_region_border("another", border);
        assert_eq!(region_border_owner().as_deref(), Some("another"));
        let _live = framework::clock::deterministic_on_this_thread(false);
        {
            let _rules = crate::horizon_rules::test_lock::hold();
            assert!(!GroundPaintLayer::RegionBorder.drawn(), "original rules: hidden");
            assert!(GroundPaintLayer::Mods.drawn());
        }
        {
            let _rules =
                crate::horizon_rules::test_lock::publish(RuleSet { city_backdrop: true, ..RuleSet::default() });
            assert!(GroundPaintLayer::RegionBorder.drawn(), "the backdrop rule draws the border");
            let _thumbnail = framework::extension::render_scope::ThumbnailScope::enter();
            assert!(!GroundPaintLayer::RegionBorder.drawn());
        }
        clear_layer(GroundPaintLayer::RegionBorder);
        assert_eq!(region_border_owner(), None);
    }

    /// Behaviour: the mods' data views are a layer of their own, drawn over the mods' shapes and under the border;
    /// setting or clearing either of the others leaves it, [`layer_vertices`] gives what it draws now, and inside a
    /// read-back or a thumbnail (saved images and region thumbnails) it draws nothing.
    /// Why: a data view is a live-view aid; saved images, region thumbnails and read-back frames must look as the
    /// original's.
    #[test]
    fn grid_overlay_layer_is_kept_apart_and_left_out_of_saved_images() {
        use framework::extension::render_scope::{ReadbackScope, ThumbnailScope};
        let layer = GroundPaintLayer::GridOverlays;
        assert_eq!(GroundPaintLayer::ALL, [GroundPaintLayer::Mods, layer, GroundPaintLayer::RegionBorder]);
        assert!(!layer.is_region_border());
        assert!(layer_vertices(layer).is_empty());
        set_layer(layer, vec![shape("b", 1, 0, 6)]);
        set_shapes(vec![shape("a", 1, 0, 3)]);
        assert_eq!(layer_stats(layer), GroundPaintStats { shapes: 1, triangles: 2 });
        clear();
        assert_eq!(layer_stats(layer).shapes, 1, "clearing the mods' paint keeps the data views");
        assert_eq!(layer_vertices(layer).len(), 6);
        {
            let _readback = ReadbackScope::enter();
            assert!(!layer.drawn() && layer_vertices(layer).is_empty());
        }
        {
            let _thumbnail = ThumbnailScope::enter();
            assert!(!layer.drawn() && layer_vertices(layer).is_empty());
        }
        assert!(layer.drawn());
        clear_layer(layer);
        assert_eq!(layer_stats(layer), GroundPaintStats::default());
    }

    #[test]
    fn the_game_terrain_is_draped_with_its_drawn_split() {
        let vertex = |x, z| InputVertex { x, z, rgba: [255; 4] };
        let tri =
            InputTri { vertices: [vertex(0.0, 0.0), vertex(16.0, 0.0), vertex(16.0, 16.0)], uv: UvMap::default() };
        let mesh = drape_for_terrain(&Terrain, &[tri]);
        // Flipped split: the centre lies on the (1,0)-(0,1) diagonal, half way up the raised corner.
        let centre: Vec<f32> = mesh.iter().filter(|v| v.x == 8.0 && v.z == 8.0).map(|v| v.y).collect();
        assert!(!centre.is_empty() && centre.iter().all(|&y| y == 4.0), "{mesh:?}");
    }
}
