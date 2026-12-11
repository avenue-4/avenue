//! The Blitz backend of `avenue-ui`: HTML and CSS laid out by Blitz (Stylo, Taffy, Parley) and drawn on the CPU
//! by Vello into an RGBA picture the game composites over the city.
//!
//! Everything here is plain Rust with no window, GPU or OS dependency: the picture is a byte buffer, input is
//! [`UiInput`] values, and hit-testing asks the document's own layout.

mod pictures;
mod shift;

pub use pictures::{PictureSource, Pictures, THEME_BASE};

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyrender::ImageRenderer;
use anyrender_vello_cpu::VelloCpuImageRenderer;
use avenue_ui::backend::{
    Disposition, HoverTip, InputResult, QueryNode, Rect, Region, Size, UiBackend, UiInput, UiLayer,
};
use avenue_ui::render::EVENT_ATTR_PREFIX;
use avenue_ui::theme::{FontAsset, StyleSheet, ThemeAsset};
use avenue_ui::tree::{Node, PatchOp, TreePatch};
use avenue_ui::{PointerButton, UiAction};
use blitz_dom::{
    Attribute, BaseDocument, DocumentConfig, FontContext, LocalName, NodeId, QualName, ScrollBehavior, ns,
};
use blitz_html::HtmlDocument;
use blitz_traits::shell::{ColorScheme, Viewport};
use parley::fontique::{Blob, Collection, CollectionOptions, SourceCache};

/// The pinned Blitz release this backend is written against.
pub const BLITZ_VERSION: &str = "0.3.0-beta.6";

/// How far around a changed box the repaint reaches, in logical pixels: room for shadows and outlines.
const DAMAGE_MARGIN: f32 = 24.0;

/// How far one wheel notch scrolls a list, in logical pixels, and the wheel's delta for one notch.
const SCROLL_STEP: f64 = 48.0;
const WHEEL_NOTCH: f64 = 100.0;

/// How fast a list closes in on where the wheel sent it: the share of the remaining way covered in a second is
/// `1 - e^-GLIDE_RATE`, so a notch is nine tenths done in about an eighth of a second.
const GLIDE_RATE: f64 = 18.0;
/// A glide with less than this left, in logical pixels, finishes at once.
const GLIDE_END: f64 = 0.25;

/// Names what a scrolling element lists: when it changes, the element starts again at its top.
const SCROLL_KEY_ATTR: &str = "data-scroll";

/// Marks a scroll rail: a bar standing right after a list that scrolls across, whose first child is the thumb. The
/// backend keeps the thumb's `left` and `width` on the part of the list that is shown, and a press or a drag on the
/// rail scrolls the list there, so a theme draws its own rail and never computes a position.
const RAIL_ATTR: &str = "data-av-rail";

/// A list scrolls by at least this much, in logical pixels, before it counts as one that scrolls.
const SCROLL_MIN: f32 = 0.5;

/// Which way a list scrolls.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Axis {
    /// Left and right (`scrollLeft`).
    Across,
    /// Up and down (`scrollTop`).
    Down,
}

/// A list the wheel set moving, and the way it still has to go along its axis.
#[derive(Clone, Copy, Debug)]
struct Glide {
    id: NodeId,
    axis: Axis,
    way: f64,
}

/// The most separate boxes one repaint draws; beyond that the closest ones are merged.
const MAX_DAMAGE_RECTS: usize = 6;

/// A partial repaint draws into a target whose sides are rounded up to these steps (in physical pixels), so the
/// renderer is kept and reused across the many slightly different damage sizes instead of being rebuilt for each.
const PATCH_STEP: (u32, u32) = (128, 64);

/// A font context that knows the given fonts and nothing else: the system's fonts are never scanned, so the UI
/// looks the same on every machine.
#[must_use]
pub fn font_context(fonts: &[FontAsset]) -> FontContext {
    let mut context = FontContext {
        collection: Collection::new(CollectionOptions { shared: false, system_fonts: false }),
        source_cache: SourceCache::default(),
    };
    for font in fonts {
        // WOFF and WOFF2 files are unpacked to the OpenType data inside; plain .ttf/.otf pass through.
        let bytes = blitz_dom::decode_font_bytes(&font.bytes);
        context.collection.register_fonts(Blob::new(Arc::new(bytes.to_vec()) as _), None);
    }
    context
}

/// What the last paint cost.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PaintStats {
    /// Style and layout.
    pub resolve: Duration,
    /// Building the scene and rasterising it.
    pub raster: Duration,
    /// The repainted area in physical pixels (`x, y, width, height`).
    pub area: [u32; 4],
    /// Whether the whole picture was repainted.
    pub full: bool,
}

/// What has to be repainted.
#[derive(Clone, Debug, PartialEq)]
enum Damage {
    None,
    /// These boxes, in logical pixels.
    Rects(Vec<Rect>),
    Full,
}

impl Damage {
    fn add(&mut self, rect: Option<Rect>) {
        match (&mut *self, rect) {
            (Damage::Full, _) => {}
            (_, None) => *self = Damage::Full,
            (Damage::None, Some(rect)) => *self = Damage::Rects(vec![rect]),
            (Damage::Rects(rects), Some(rect)) => rects.push(rect),
        }
    }
}

/// Where the pointer's elements stood in the tree when what they were in went away.
#[derive(Default)]
struct Lost {
    hover: Option<Vec<usize>>,
    pressed: Option<Vec<usize>>,
}

/// A box that changed, with the boxes of its ancestors as they were before: the repaint covers the innermost
/// ancestor that kept its place.
struct Touched {
    chain: Vec<(NodeId, Rect)>,
    /// A node put in under the chain's first element: when it takes no part in its parent's layout, only its own
    /// box needs a repaint.
    inserted: Option<NodeId>,
}

/// How an element takes part in its parent's layout.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Flow {
    /// It is not shown and takes no room.
    Hidden,
    /// It is placed on its own (absolute or fixed): its siblings do not move for it.
    Apart,
    InFlow,
}

/// The Blitz UI engine.
pub struct BlitzBackend {
    doc: HtmlDocument,
    renderer: VelloCpuImageRenderer,
    /// A second renderer sized to the damaged area, for partial repaints.
    patch_renderer: VelloCpuImageRenderer,
    patch_pixels: Vec<u8>,
    patch_size: (u32, u32),
    /// The boxes the last paint redrew, in physical pixels.
    painted: Vec<[u32; 4]>,
    /// The `<av-view>` holes of the document, found once per change of its structure.
    views: Option<Vec<NodeId>>,
    /// The scroll rails of the document (`data-av-rail`), found once per change of its structure.
    rails: Option<Vec<NodeId>>,
    /// The rail the primary button went down on: while it is held, the list follows the pointer.
    rail_drag: Option<NodeId>,
    fonts: Vec<FontAsset>,
    css: String,
    /// The pictures the page may load, shared with every document built here.
    pictures: Arc<Pictures>,
    /// How many pictures the document had taken in at the last resolve.
    delivered: usize,
    /// The tree as last applied: what a rebuilt document is filled from.
    tree: Option<Node>,
    /// The document node of the tree's root element.
    root: Option<NodeId>,
    size: Size,
    scale: f32,
    time: f64,
    /// The document has to be built again (fonts or styles changed).
    stale: bool,
    /// Style and layout are out of date.
    unresolved: bool,
    damage: Damage,
    touched: Vec<Touched>,
    /// The area still animating after the last change.
    animating: Option<Rect>,
    /// The element under the pointer.
    hover: Option<NodeId>,
    /// The element the primary button went down on.
    pressed: Option<NodeId>,
    /// The click the pressed element answered with when the button went down: a release clicks only while the
    /// element still answers with it, so a list that hands the pressed row to another item does not click that item.
    pressed_click: Option<String>,
    /// The lists the wheel set moving, each with the way it still has to go.
    glides: Vec<Glide>,
    /// Each element's style and box from before the hover moved, until the next paint: a hover style can reach past
    /// the hovered element (a row lit by the label in it, a caption lit by its key's `:hover +`), and the elements
    /// whose style the move changed are found by comparing.
    hover_styles: HashMap<NodeId, (Option<usize>, Option<Rect>)>,
    stats: PaintStats,
}

fn union(a: Rect, b: Rect) -> Rect {
    let (x0, y0) = (a.x.min(b.x), a.y.min(b.y));
    let (x1, y1) = ((a.x + a.width).max(b.x + b.width), (a.y + a.height).max(b.y + b.height));
    Rect { x: x0, y: y0, width: x1 - x0, height: y1 - y0 }
}

fn area_of(rect: Rect) -> f32 {
    rect.width * rect.height
}

/// Merges damaged boxes into at most [`MAX_DAMAGE_RECTS`]: the pair that costs the least extra area goes together
/// first, boxes that overlap or nearly touch always do, and distant ones (two opposite corners of the screen) stay
/// apart instead of becoming one box over the whole picture.
fn cluster(mut rects: Vec<Rect>) -> Vec<Rect> {
    rects.retain(|rect| rect.width > 0.0 && rect.height > 0.0);
    // Past this many boxes the pairing is not worth its cost: one box over them all.
    if rects.len() > 48 {
        return rects.into_iter().reduce(union).into_iter().collect();
    }
    loop {
        let mut best: Option<(usize, usize, f32)> = None;
        for i in 0..rects.len() {
            for j in i + 1..rects.len() {
                let growth = area_of(union(rects[i], rects[j])) - area_of(rects[i]) - area_of(rects[j]);
                if best.is_none_or(|(_, _, least)| growth < least) {
                    best = Some((i, j, growth));
                }
            }
        }
        let Some((i, j, growth)) = best else { return rects };
        let close = growth <= 0.25 * (area_of(rects[i]) + area_of(rects[j]));
        if !close && rects.len() <= MAX_DAMAGE_RECTS {
            return rects;
        }
        let merged = union(rects[i], rects[j]);
        rects.swap_remove(j);
        rects[i] = merged;
    }
}

fn qual(name: &str, svg: bool) -> QualName {
    QualName::new(None, if svg { ns!(svg) } else { ns!(html) }, LocalName::from(name))
}

fn attr_name(name: &str) -> QualName {
    QualName::new(None, ns!(), LocalName::from(name))
}

/// Makes theme CSS safe to put in the page's `<style>`: nothing in it can close the element, and `@import` rules
/// are turned into an unknown at-rule, which the CSS parser drops.
fn harden_css(css: &str) -> String {
    let mut out = String::with_capacity(css.len());
    let mut copied = 0;
    for (at, first) in css.char_indices() {
        let rest = &css[at..];
        // The tag name ends the element in any case of letters.
        let replacement = match first {
            '<' if rest.get(..7).is_some_and(|head| head.eq_ignore_ascii_case("</style")) => "<\\",
            '@' if is_import(&rest[1..]) => "@-av-no-",
            _ => continue,
        };
        out.push_str(&css[copied..at]);
        out.push_str(replacement);
        copied = at + 1;
    }
    out.push_str(&css[copied..]);
    out
}

/// Whether the identifier at the start of `text` begins with `import`, with CSS escapes (`\69 mport`) read as the
/// CSS parser reads them.
fn is_import(text: &str) -> bool {
    let mut chars = text.chars().peekable();
    "import".chars().all(|wanted| {
        let found = match chars.next() {
            Some('\\') => {
                let mut code = None;
                for _ in 0..6 {
                    let Some(digit) = chars.peek().and_then(|c| c.to_digit(16)) else { break };
                    code = Some(code.unwrap_or(0) * 16 + digit);
                    chars.next();
                }
                match code {
                    Some(code) => {
                        // One white space after the digits belongs to the escape.
                        if chars.next_if_eq(&'\r').is_some() {
                            chars.next_if_eq(&'\n');
                        } else {
                            chars.next_if(|c| matches!(c, ' ' | '\t' | '\n' | '\x0c'));
                        }
                        char::from_u32(code)
                    }
                    None => chars.next(),
                }
            }
            other => other,
        };
        found.is_some_and(|c| c.eq_ignore_ascii_case(&wanted))
    })
}

fn new_document(css: &str, fonts: &[FontAsset], pictures: &Arc<Pictures>, size: Size, scale: f32) -> HtmlDocument {
    let config = DocumentConfig {
        viewport: Some(Viewport::new(size.width, size.height, scale, ColorScheme::Light)),
        font_ctx: Some(font_context(fonts)),
        base_url: Some(THEME_BASE.to_owned()),
        net_provider: Some(Arc::clone(pictures) as _),
        ..DocumentConfig::default()
    };
    let css = harden_css(css);
    let html = format!("<!DOCTYPE html><html><head><style>{css}</style></head><body></body></html>");
    HtmlDocument::from_html(&html, config)
}

impl BlitzBackend {
    /// A backend with an empty document of the given size.
    #[must_use]
    pub fn new(size: Size, scale: f32) -> BlitzBackend {
        let size = Size { width: size.width.max(1), height: size.height.max(1) };
        let pictures = Arc::new(Pictures::default());
        let mut renderer = VelloCpuImageRenderer::new(size.width, size.height);
        let mut patch_renderer = VelloCpuImageRenderer::new(1, 1);
        // The UI draws the same few glyphs again and again: keep them rasterised.
        renderer.set_glyph_caching(true);
        patch_renderer.set_glyph_caching(true);
        BlitzBackend {
            doc: new_document("", &[], &pictures, size, scale),
            renderer,
            patch_renderer,
            patch_pixels: Vec::new(),
            patch_size: (1, 1),
            painted: Vec::new(),
            views: None,
            rails: None,
            rail_drag: None,
            fonts: Vec::new(),
            css: String::new(),
            pictures,
            delivered: 0,
            tree: None,
            root: None,
            size,
            scale,
            time: 0.0,
            stale: false,
            unresolved: true,
            damage: Damage::Full,
            touched: Vec::new(),
            animating: None,
            hover: None,
            pressed: None,
            pressed_click: None,
            glides: Vec::new(),
            hover_styles: HashMap::new(),
            stats: PaintStats::default(),
        }
    }

    /// The document, for inspection.
    #[must_use]
    pub fn document(&self) -> &BaseDocument {
        &self.doc
    }

    /// What the last paint cost.
    #[must_use]
    pub fn stats(&self) -> PaintStats {
        self.stats
    }

    /// The boxes the last paint redrew (`x, y, width, height`, physical pixels): a few small ones when distant
    /// parts of the HUD changed, where `PaintStats::area` is their union.
    #[must_use]
    pub fn damage_rects(&self) -> &[[u32; 4]] {
        &self.painted
    }

    /// Whether a list that scrolls is under the point: a host asks before it takes a trackpad's scroll for the HUD
    /// rather than leaving it to what the gesture does elsewhere.
    pub fn scrolls_at(&mut self, x: f32, y: f32) -> bool {
        self.element_at(x, y).is_some_and(|hit| self.styled_scroller(hit).is_some())
    }

    /// How far the element scrolls across and down, in logical pixels: what its content runs past its box on each axis
    /// its style lets it scroll, 0 on the others.
    fn scroll_room(&self, id: NodeId) -> (f32, f32) {
        let styled = |property| matches!(self.doc.resolved_style_value(id, property).as_str(), "auto" | "scroll");
        let Some(node) = self.doc.get_node(id) else { return (0.0, 0.0) };
        let layout = node.final_layout();
        let across = if styled("overflow-x") { layout.scroll_width() } else { 0.0 };
        let down = if styled("overflow-y") { layout.scroll_height() } else { 0.0 };
        (across, down)
    }

    /// The list a wheel or a swipe of (`dx`, `dy`) moves when it starts at `id`, with the axis it moves along and the
    /// part of the motion that goes there: the nearest element at or above `id` that scrolls the way the motion
    /// mostly goes. A list that scrolls only across also takes an up-and-down motion, so a plain mouse wheel moves a
    /// row of tiles; a sideways motion over a list that scrolls only down is left to what is around it. A motion that
    /// is not a finite number moves nothing: it would leave a NaN scroll offset behind.
    fn scroll_target(&self, id: NodeId, dx: f32, dy: f32) -> Option<(NodeId, Axis, f32)> {
        if (dx == 0.0 && dy == 0.0) || !dx.is_finite() || !dy.is_finite() {
            return None;
        }
        let sideways = dx.abs() > dy.abs();
        let mut at = Some(id);
        while let Some(id) = at {
            let (across, down) = self.scroll_room(id);
            let (across, down) = (across >= SCROLL_MIN, down >= SCROLL_MIN);
            match (sideways, across, down) {
                (true, true, _) => return Some((id, Axis::Across, dx)),
                (false, _, true) => return Some((id, Axis::Down, dy)),
                (false, true, false) => return Some((id, Axis::Across, dy)),
                _ => {}
            }
            if Some(id) == self.root {
                break;
            }
            at = self.doc.get_node(id).and_then(|node| node.parent);
        }
        None
    }

    /// The scroll rails, found again only when the document's structure changed.
    fn rail_ids(&mut self) -> Vec<NodeId> {
        if self.rails.is_none() {
            let selector = format!("[{RAIL_ATTR}]");
            self.rails = Some(self.doc.query_selector_all(&selector).map(|ids| ids.to_vec()).unwrap_or_default());
        }
        self.rails.clone().unwrap_or_default()
    }

    /// The list a rail stands for: the element just before it.
    fn rail_list(&self, rail: NodeId) -> Option<NodeId> {
        let parent = self.doc.get_node(self.doc.get_node(rail)?.parent?)?;
        let at = parent.children.iter().position(|child| *child == rail)?;
        parent.children[..at].iter().rev().copied().find(|id| self.doc.get_node(*id).is_some_and(|n| n.is_element()))
    }

    /// A list's shown width, how far it scrolls across, and where it is scrolled to, in logical pixels.
    fn across_of(&self, list: NodeId) -> Option<(f64, f64, f64)> {
        let node = self.doc.get_node(list)?;
        let layout = node.final_layout();
        let shown = layout.size.width - layout.border.left - layout.border.right - layout.scrollbar_size.width;
        Some((f64::from(shown.max(0.0)), f64::from(layout.scroll_width()), node.scroll_offset().x))
    }

    /// Puts a rail's thumb over the part of its list that is shown. True when the thumb moved, so the document has
    /// to be styled again.
    fn place_thumb(&mut self, rail: NodeId) -> bool {
        let Some(list) = self.rail_list(rail) else { return false };
        let Some((shown, room, offset)) = self.across_of(list) else { return false };
        let Some(thumb) = self.doc.get_node(rail).and_then(|node| {
            node.children.iter().copied().find(|id| self.doc.get_node(*id).is_some_and(|n| n.is_element()))
        }) else {
            return false;
        };
        let whole = shown + room;
        let (left, width) = if whole <= 0.0 || room < f64::from(SCROLL_MIN) {
            (0.0, 100.0)
        } else {
            (100.0 * offset / whole, 100.0 * shown / whole)
        };
        let style = format!("left: {left:.2}%; width: {width:.2}%");
        if self.doc.get_node(thumb).and_then(|node| node.attr(LocalName::from("style"))) == Some(style.as_str()) {
            return false;
        }
        self.touch(thumb);
        self.doc.mutate().set_attribute(thumb, attr_name("style"), &style);
        true
    }

    /// Puts every rail's thumb where its list is. True when any moved.
    fn place_thumbs(&mut self) -> bool {
        let mut moved = false;
        for rail in self.rail_ids() {
            moved |= self.place_thumb(rail);
        }
        moved
    }

    /// Scrolls a rail's list so that the thumb is centred on `x`: gliding there for a press, at once while dragged.
    fn rail_seek(&mut self, rail: NodeId, x: f32, glide: bool) {
        let Some(list) = self.rail_list(rail) else { return };
        let (Some((shown, room, offset)), Some(bar)) = (self.across_of(list), self.rect_of(rail)) else { return };
        if room < f64::from(SCROLL_MIN) || bar.width <= 0.0 {
            return;
        }
        let share = f64::from(((x - bar.x) / bar.width).clamp(0.0, 1.0));
        let target = (share * (shown + room) - shown / 2.0).clamp(0.0, room);
        self.stop_glide(list, Axis::Across);
        let way = target - offset;
        if glide {
            if way.abs() >= GLIDE_END {
                self.glides.push(Glide { id: list, axis: Axis::Across, way });
            }
        } else if way != 0.0 {
            self.scroll_now(list, Axis::Across, way);
        }
    }

    /// Marks the whole picture as out of date: the next paint redraws everything.
    pub fn invalidate(&mut self) {
        self.damage = Damage::Full;
    }

    /// Builds the document again from the current fonts, styles and tree.
    fn rebuild(&mut self) {
        self.doc = new_document(&self.css, &self.fonts, &self.pictures, self.size, self.scale);
        self.delivered = 0;
        self.root = None;
        self.views = None;
        self.rails = None;
        self.rail_drag = None;
        self.hover = None;
        self.pressed = None;
        self.pressed_click = None;
        self.glides.clear();
        self.hover_styles.clear();
        self.touched.clear();
        self.stale = false;
        if let Some(tree) = self.tree.take() {
            self.replace_root(&tree);
            self.tree = Some(tree);
        }
        self.unresolved = true;
        self.damage = Damage::Full;
    }

    fn fresh(&mut self) {
        if self.stale {
            self.rebuild();
        }
    }

    /// Sets where `game://` pictures come from (item art the game draws from the player's install).
    pub fn set_picture_source(&mut self, source: Option<PictureSource>) {
        self.pictures.set_game(source);
        self.stale = true;
    }

    /// Brings style and layout up to date.
    fn resolve(&mut self) {
        self.fresh();
        if self.unresolved {
            self.resolve_document();
            self.unresolved = false;
        }
    }

    /// Styles and lays out the document, then takes in the pictures that arrived and lays out again if any did.
    fn resolve_document(&mut self) {
        self.doc.resolve(self.time);
        let delivered = self.pictures.delivered();
        if delivered != self.delivered {
            self.delivered = delivered;
            self.doc.handle_messages();
            self.doc.resolve(self.time);
            self.damage = Damage::Full;
        }
        // The rails follow the new layout: a list that got longer or shorter has a thumb of another size.
        if self.place_thumbs() {
            self.doc.resolve(self.time);
        }
    }

    fn build(&mut self, node: &Node, svg: bool) -> NodeId {
        self.build_at(node, svg, 0)
    }

    /// Builds the document nodes of a tree. Elements deeper than [`avenue_ui::MAX_TREE_DEPTH`] are cut off (the
    /// renderer never makes such a tree, but this recursion must not depend on it).
    fn build_at(&mut self, node: &Node, svg: bool, depth: usize) -> NodeId {
        match node {
            Node::Text(text) => self.doc.mutate().create_text_node(text),
            Node::Element(element) => {
                let svg = svg || element.tag == "svg";
                let mut attrs: Vec<Attribute> = element
                    .attrs
                    .iter()
                    .map(|(name, value)| Attribute { name: attr_name(name), value: value.clone() })
                    .collect();
                // An inline picture is handed to the SVG reader as text, which wants the namespace spelled out.
                if element.tag == "svg" && element.attr("xmlns").is_none() {
                    attrs.push(Attribute { name: attr_name("xmlns"), value: "http://www.w3.org/2000/svg".into() });
                }
                let id = self.doc.mutate().create_element(qual(&element.tag, svg), attrs);
                if depth < avenue_ui::MAX_TREE_DEPTH {
                    let children: Vec<NodeId> =
                        element.children.iter().map(|child| self.build_at(child, svg, depth + 1)).collect();
                    self.doc.mutate().append_children(id, &children);
                }
                id
            }
        }
    }

    fn replace_root(&mut self, tree: &Node) {
        let Ok(Some(body)) = self.doc.query_selector("body") else { return };
        let root = self.build(tree, false);
        let mut mutator = self.doc.mutate();
        mutator.remove_and_drop_all_children(body);
        mutator.append_children(body, &[root]);
        drop(mutator);
        self.root = Some(root);
        self.rails = None;
        self.rail_drag = None;
        self.hover = None;
        self.pressed = None;
        self.pressed_click = None;
        self.glides.clear();
        self.hover_styles.clear();
        self.damage = Damage::Full;
    }

    /// The document node at a tree path.
    fn node_at(&self, path: &[usize]) -> Option<NodeId> {
        let mut id = self.root?;
        for index in path {
            id = *self.doc.get_node(id)?.children.get(*index)?;
        }
        Some(id)
    }

    /// The tree path of a document node under the root.
    fn path_of(&self, id: NodeId) -> Option<Vec<usize>> {
        let root = self.root?;
        let mut path = Vec::new();
        let mut at = id;
        while at != root {
            let parent = self.doc.get_node(at)?.parent?;
            path.push(self.doc.get_node(parent)?.children.iter().position(|child| *child == at)?);
            at = parent;
        }
        path.reverse();
        Some(path)
    }

    /// Notes the pointer's elements that sit under `victim`, which is about to be removed: their places in the tree
    /// are looked up again once the patch is in, so a press or a hover survives the change of what is around it.
    fn note_lost(&self, victim: NodeId, lost: &mut Lost) {
        for (held, path) in [(self.hover, &mut lost.hover), (self.pressed, &mut lost.pressed)] {
            if path.is_none()
                && let Some(held) = held.filter(|held| self.is_inside(*held, victim))
            {
                *path = self.path_of(held);
            }
        }
    }

    /// Whether the element `id` is drawn: neither it nor any element above it has `display: none`, and it is not
    /// `visibility: hidden` (or `collapse`, which it inherits). A hole that is not drawn must not be filled by the
    /// game either.
    fn is_shown(&self, id: NodeId) -> bool {
        if matches!(self.doc.resolved_style_value(id, "visibility").as_str(), "hidden" | "collapse") {
            return false;
        }
        let mut at = Some(id);
        while let Some(id) = at {
            let Some(node) = self.doc.get_node(id) else { return false };
            if node.is_element() && self.doc.resolved_style_value(id, "display") == "none" {
                return false;
            }
            if Some(id) == self.root {
                break;
            }
            at = node.parent;
        }
        true
    }

    /// The `<av-view>` holes, found again only when the document's structure changed.
    fn view_ids(&mut self) -> Vec<NodeId> {
        if self.views.is_none() {
            self.views =
                Some(self.doc.query_selector_all("[data-av-view]").map(|ids| ids.to_vec()).unwrap_or_default());
        }
        self.views.clone().unwrap_or_default()
    }

    /// The nearest element at or above `id` whose style lets it scroll either way, whether or not its content
    /// overflows now.
    fn styled_scroller(&self, id: NodeId) -> Option<NodeId> {
        let mut at = Some(id);
        while let Some(id) = at {
            for property in ["overflow-y", "overflow-x"] {
                if matches!(self.doc.resolved_style_value(id, property).as_str(), "auto" | "scroll") {
                    return Some(id);
                }
            }
            if Some(id) == self.root {
                break;
            }
            at = self.doc.get_node(id).and_then(|node| node.parent);
        }
        None
    }

    /// Sends `id` a wheel's `delta` further along `axis` (positive away from the player, which shows what is above, or
    /// what is on the left): the list glides there over the next ticks. The scroll stays in this element: at either
    /// end it does not move what is around it.
    fn wheel_scroll(&mut self, id: NodeId, axis: Axis, delta: f32) {
        let by = -f64::from(delta) * SCROLL_STEP / WHEEL_NOTCH;
        let Some(node) = self.doc.get_node(id) else { return };
        let layout = node.final_layout();
        let (offset, end) = match axis {
            Axis::Across => (node.scroll_offset().x, f64::from(layout.scroll_width())),
            Axis::Down => (node.scroll_offset().y, f64::from(layout.scroll_height())),
        };
        // A wheel turned the other way drops what was still to go.
        let left = self.stop_glide(id, axis).filter(|left| left * by > 0.0).unwrap_or(0.0);
        let way = (left + by).clamp(-offset, (end - offset).max(-offset));
        if way.abs() >= GLIDE_END {
            self.glides.push(Glide { id, axis, way });
        }
    }

    /// Stops the glide of `id` along `axis` and returns what was left of it.
    fn stop_glide(&mut self, id: NodeId, axis: Axis) -> Option<f64> {
        let at = self.glides.iter().position(|glide| glide.id == id && glide.axis == axis)?;
        Some(self.glides.swap_remove(at).way)
    }

    /// Moves what is in `id` up (or left) by `by` logical pixels. Only the offset changes, so nothing is styled or laid
    /// out again: the element's own box is all there is to repaint, with the thumb of a rail that stands for it.
    fn scroll_now(&mut self, id: NodeId, axis: Axis, by: f64) {
        self.resolve();
        let (dx, dy) = match axis {
            Axis::Across => (by, 0.0),
            Axis::Down => (0.0, by),
        };
        self.doc.scroll_by(id, dx, dy, ScrollBehavior::Instant);
        let rect = self.rect_of(id);
        self.damage.add(rect.map(Self::margin));
        if axis == Axis::Across {
            let rails: Vec<NodeId> =
                self.rail_ids().into_iter().filter(|rail| self.rail_list(*rail) == Some(id)).collect();
            for rail in rails {
                if self.place_thumb(rail) {
                    self.unresolved = true;
                }
            }
        }
    }

    /// Advances the gliding lists by `dt` seconds. True while any of them moved. A `dt` that is not a finite number
    /// moves nothing (the glides wait for the next tick).
    fn tick_scroll(&mut self, dt: f32) -> bool {
        if !dt.is_finite() {
            return false;
        }
        let share = 1.0 - (-GLIDE_RATE * f64::from(dt)).exp();
        let mut moved = false;
        for Glide { id, axis, way } in std::mem::take(&mut self.glides) {
            if self.doc.get_node(id).is_none() {
                continue;
            }
            let mut step = way * share;
            if (way - step).abs() < GLIDE_END {
                step = way;
            } else {
                self.glides.push(Glide { id, axis, way: way - step });
            }
            self.scroll_now(id, axis, step);
            moved = true;
        }
        moved
    }

    /// The first element under `id`, itself included, that has the attribute.
    fn find_attr(&self, id: NodeId, name: &str) -> Option<NodeId> {
        let node = self.doc.get_node(id)?;
        if node.attr(LocalName::from(name)).is_some() {
            return Some(id);
        }
        node.children.iter().find_map(|child| self.find_attr(*child, name))
    }

    /// Whether the wheel is the HUD's at `id`: an ancestor scrolls, or the pointer is over a hole the game draws in
    /// (what is drawn there decides what a wheel does).
    fn scrolls(&self, id: NodeId) -> bool {
        self.styled_scroller(id).is_some() || self.closest_attr(id, "data-av-view").is_some()
    }

    fn rect_of(&self, id: NodeId) -> Option<Rect> {
        let rect = self.doc.get_client_bounding_rect(id)?;
        // The document moves a scrolled element's own box by its scroll offset, which only moves what is in it.
        let (sx, sy) =
            self.doc.get_node(id).map_or((0.0, 0.0), |node| (node.scroll_offset().x, node.scroll_offset().y));
        Some(Rect {
            x: (rect.x + sx) as f32,
            y: (rect.y + sy) as f32,
            width: rect.width as f32,
            height: rect.height as f32,
        })
    }

    /// The elements from `id` up to the root, with their boxes as they are now.
    fn chain(&self, id: NodeId) -> Vec<(NodeId, Rect)> {
        let mut chain = Vec::new();
        let mut at = Some(id);
        while let Some(id) = at {
            let Some(node) = self.doc.get_node(id) else { break };
            if node.is_element()
                && let Some(rect) = self.rect_of(id)
            {
                chain.push((id, rect));
            }
            if Some(id) == self.root {
                break;
            }
            at = node.parent;
        }
        chain
    }

    /// Remembers that the box of `id` is about to change.
    fn touch(&mut self, id: NodeId) {
        self.touch_with(id, None);
    }

    fn touch_with(&mut self, id: NodeId, inserted: Option<NodeId>) {
        if self.unresolved && self.touched.is_empty() && self.damage == Damage::Full {
            return;
        }
        let chain = self.chain(id);
        self.touched.push(Touched { chain, inserted });
    }

    fn flow_of(&self, id: NodeId) -> Flow {
        if self.doc.resolved_style_value(id, "display") == "none" {
            return Flow::Hidden;
        }
        match self.doc.resolved_style_value(id, "position").as_str() {
            "absolute" | "fixed" => Flow::Apart,
            _ => Flow::InFlow,
        }
    }

    /// The box around `rect` that a repaint reaches: room for shadows and outlines.
    fn margin(rect: Rect) -> Rect {
        Rect {
            x: rect.x - DAMAGE_MARGIN,
            y: rect.y - DAMAGE_MARGIN,
            width: rect.width + 2.0 * DAMAGE_MARGIN,
            height: rect.height + 2.0 * DAMAGE_MARGIN,
        }
    }

    /// Which computed style the element has: the same value until the element is styled again.
    fn style_key(&self, id: NodeId) -> Option<usize> {
        let node = self.doc.get_node(id)?;
        let styles = node.primary_styles()?;
        Some(std::ptr::from_ref(&***styles).addr())
    }

    /// Notes every element's style and box before the hover moves, unless the picture is repainted whole anyway or
    /// an earlier move is still waiting for its paint (its notes are the ones the picture shows).
    fn note_styles(&mut self) {
        if !self.hover_styles.is_empty() || self.damage == Damage::Full {
            return;
        }
        let mut notes = HashMap::new();
        let mut stack: Vec<NodeId> = self.root.into_iter().collect();
        while let Some(id) = stack.pop() {
            let Some(node) = self.doc.get_node(id) else { continue };
            if node.is_element() {
                notes.insert(id, (self.style_key(id), self.rect_of(id)));
            }
            stack.extend(node.children.iter().copied());
        }
        self.hover_styles = notes;
    }

    /// Damages what the hover's styles changed, now that the document is styled again: the old and new boxes of each
    /// element whose style changed and, when its box moved, the innermost ancestor that kept its place.
    fn settle_hover_styles(&mut self) {
        let notes = std::mem::take(&mut self.hover_styles);
        for (&id, &(style, before)) in &notes {
            // An element the patch removed was damaged by the patch.
            if self.doc.get_node(id).is_none() || self.style_key(id) == style {
                continue;
            }
            let after = self.rect_of(id);
            for rect in [before, after].into_iter().flatten().filter(|rect| rect.width > 0.0 && rect.height > 0.0) {
                self.damage.add(Some(Self::margin(rect)));
            }
            if before != after {
                let mut chain = Vec::new();
                let mut at = Some(id);
                while let Some(node) = at {
                    if let Some(&(_, Some(rect))) = notes.get(&node) {
                        chain.push((node, rect));
                    }
                    if Some(node) == self.root {
                        break;
                    }
                    at = self.doc.get_node(node).and_then(|node| node.parent);
                }
                self.touched.push(Touched { chain, inserted: None });
            }
        }
    }

    /// Turns the touched boxes into damage, now that the layout is new: each one repaints the innermost ancestor
    /// whose box did not move.
    fn settle_damage(&mut self) {
        self.settle_hover_styles();
        for touched in std::mem::take(&mut self.touched) {
            // A node that was put in and stands apart (a tooltip, a toast) moves nothing: its own box is all.
            if let Some(node) = touched.inserted.filter(|node| self.doc.get_node(*node).is_some()) {
                match self.flow_of(node) {
                    Flow::Hidden => continue,
                    Flow::Apart => {
                        let rect = self.rect_of(node).filter(|rect| rect.width > 0.0 && rect.height > 0.0);
                        if let Some(rect) = rect {
                            self.damage.add(Some(Self::margin(rect)));
                            continue;
                        }
                    }
                    Flow::InFlow => {}
                }
            }
            let stable = touched.chain.iter().find_map(|(id, before)| {
                let after = self.rect_of(*id)?;
                (after == *before && after.width > 0.0 && after.height > 0.0 && Some(*id) != self.root).then_some(after)
            });
            self.damage.add(stable.map(Self::margin));
        }
    }

    /// Whether `(x, y)` is cut away from `id`: a box it is laid out in clips its overflow (`hidden`, `auto`,
    /// `scroll`) and the point is outside that box, so no part of `id` is visible there.
    fn clipped(&self, id: NodeId, x: f32, y: f32) -> bool {
        // Text and inline elements have no box they are placed in: their parent stands for it.
        let holder = |node: &blitz_dom::Node| node.containing_block();
        let mut at = self.doc.get_node(id).and_then(holder);
        while let Some(id) = at {
            let Some(node) = self.doc.get_node(id) else { break };
            // The page around the UI passes its overflow to the viewport: it clips nothing.
            if node.element_data().is_some_and(|e| matches!(&*e.name.local, "body" | "html")) {
                break;
            }
            let clips = |property| !matches!(self.doc.resolved_style_value(id, property).as_str(), "" | "visible");
            let (across, down) = (clips("overflow-x"), clips("overflow-y"));
            if (across || down)
                && let Some(rect) = self.rect_of(id)
                && ((across && (x < rect.x || x > rect.x + rect.width))
                    || (down && (y < rect.y || y > rect.y + rect.height)))
            {
                return true;
            }
            at = holder(node);
        }
        false
    }

    /// The topmost box at a point that is visible there, searching `id` and what it paints, front to back. The
    /// document's own hit test knows nothing of clipping and gives only its first answer; this is the search for
    /// what lies under an answer that was clipped away. Boxes are tested by their rectangles.
    fn visible_at(&self, id: NodeId, x: f32, y: f32) -> Option<NodeId> {
        let node = self.doc.get_node(id)?;
        let style = |property| self.doc.resolved_style_value(id, property);
        if node.is_element() && matches!(style("visibility").as_str(), "hidden" | "collapse") {
            return None;
        }
        let context = node.stacking_context.as_deref();
        let in_front = context.into_iter().flat_map(|c| c.pos_z_hoisted_children().rev()).map(|c| c.node_id);
        let behind = context.into_iter().flat_map(|c| c.neg_z_hoisted_children().rev()).map(|c| c.node_id);
        let painted: Vec<NodeId> = node.paint_children.borrow().iter().flatten().rev().copied().collect();
        if let Some(found) = in_front.chain(painted).chain(behind).find_map(|child| self.visible_at(child, x, y)) {
            return Some(found);
        }
        let rect = self.rect_of(id)?;
        let inside = x >= rect.x && x <= rect.x + rect.width && y >= rect.y && y <= rect.y + rect.height;
        (node.is_element() && inside && style("pointer-events") != "none" && !self.clipped(id, x, y)).then_some(id)
    }

    /// The element of the UI at a point, or `None` where the city shows through.
    fn element_at(&mut self, x: f32, y: f32) -> Option<NodeId> {
        self.resolve();
        let root = self.root?;
        let mut hit = self.doc.hit(x, y)?.node_id;
        if self.clipped(hit, x, y) {
            // From the page's root element: that is where boxes raised with `z-index` are listed.
            hit = self.visible_at(self.doc.root_element().id, x, y)?;
        }
        let mut id = self.doc.nearest_non_anonymous_ancestor(hit)?;
        while !self.doc.get_node(id)?.is_element() {
            id = self.doc.get_node(id)?.parent?;
        }
        // Only what is inside the UI's root counts: the page around it is not UI.
        let mut at = id;
        loop {
            if at == root {
                return (id != root).then_some(id);
            }
            at = self.doc.get_node(at)?.parent?;
        }
    }

    fn is_inside(&self, id: NodeId, ancestor: NodeId) -> bool {
        let mut at = Some(id);
        while let Some(id) = at {
            if id == ancestor {
                return true;
            }
            at = self.doc.get_node(id).and_then(|node| node.parent);
        }
        false
    }

    /// The nearest element at or above `id` that has the attribute, and its value.
    fn closest_attr(&self, id: NodeId, name: &str) -> Option<(NodeId, String)> {
        let mut at = Some(id);
        while let Some(id) = at {
            let node = self.doc.get_node(id)?;
            if let Some(value) = node.attr(LocalName::from(name)) {
                return Some((id, value.to_owned()));
            }
            if Some(id) == self.root {
                break;
            }
            at = node.parent;
        }
        None
    }

    /// The `on:click` text `id` answers a click with: its own, or that of its nearest element above that has one.
    fn click_of(&self, id: NodeId) -> Option<String> {
        self.closest_attr(id, &format!("{EVENT_ATTR_PREFIX}click")).map(|(_, text)| text)
    }

    /// The actions for `event` of the nearest element at or above `id` that has any.
    fn actions(&self, id: NodeId, event: &str) -> Vec<UiAction> {
        let name = format!("{EVENT_ATTR_PREFIX}{event}");
        let mut at = Some(id);
        while let Some(id) = at {
            let Some(node) = self.doc.get_node(id) else { break };
            if let Some(text) = node.attr(LocalName::from(name.as_str())) {
                return UiAction::decode(text).into_iter().flat_map(UiAction::flatten).collect();
            }
            if Some(id) == self.root {
                break;
            }
            at = node.parent;
        }
        Vec::new()
    }

    fn move_hover(&mut self, x: f32, y: f32) -> Option<NodeId> {
        let hit = self.element_at(x, y);
        if hit != self.hover {
            // The two boxes repaint; what the hover's styles change past them is found at the paint.
            for id in [self.hover, hit].into_iter().flatten() {
                self.touch(id);
            }
            self.hover = hit;
        }
        // The document hovers what its own hit test finds: where that is clipped away, hover what is visible
        // there instead (by its centre), or nothing.
        let clipped = self.doc.hit(x, y).is_some_and(|found| self.clipped(found.node_id, x, y));
        let changed = if clipped {
            match hit.and_then(|id| self.rect_of(id)) {
                Some(rect) => {
                    let (cx, cy) = rect.center();
                    self.doc.set_hover_to(cx, cy)
                }
                None => self.doc.clear_hover(),
            }
        } else {
            self.doc.set_hover_to(x, y)
        };
        if changed {
            self.note_styles();
            self.unresolved = true;
        }
        hit
    }

    fn describe(&self, id: NodeId) -> Option<QueryNode> {
        let node = self.doc.get_node(id)?;
        let element = node.element_data()?;
        let actions = element
            .attrs()
            .iter()
            .filter_map(|attr| {
                let event = attr.name.local.strip_prefix(EVENT_ATTR_PREFIX)?;
                Some(format!("{event}={}", attr.value))
            })
            .collect();
        Some(QueryNode {
            tag: element.name.local.to_string(),
            id: node.attr(LocalName::from("id")).unwrap_or_default().to_owned(),
            class: node.attr(LocalName::from("class")).unwrap_or_default().to_owned(),
            text: node.text_content(),
            rect: self.rect_of(id).unwrap_or_default(),
            actions,
        })
    }

    /// Makes every shown `<av-view>` a hole in the picture, within the area just painted: whatever the UI drew
    /// behind it (a panel's background) is cleared, so what the game draws there shows through. A hidden one is
    /// left alone: the game draws nothing into it.
    fn punch_views(&self, ids: &[NodeId], layer: &mut UiLayer, [ax, ay, aw, ah]: [u32; 4]) {
        for &id in ids.iter().filter(|id| self.is_shown(**id)) {
            let Some(rect) = self.rect_of(id) else { continue };
            // The corner radius in pixels, or in percent of the shorter side.
            let radius = self.doc.resolved_style_value(id, "border-top-left-radius");
            let radius = match radius.strip_suffix('%') {
                Some(percent) => percent.parse::<f32>().unwrap_or(0.0) / 100.0 * rect.width.min(rect.height),
                None => radius.trim_end_matches("px").parse::<f32>().unwrap_or(0.0),
            } * self.scale;
            let (x0, y0) = (rect.x * self.scale, rect.y * self.scale);
            let (x1, y1) = (x0 + rect.width * self.scale, y0 + rect.height * self.scale);
            let radius = radius.min((x1 - x0) / 2.0).min((y1 - y0) / 2.0).max(0.0);
            let columns = (x0.floor().max(ax as f32) as u32)..(x1.ceil().min((ax + aw) as f32) as u32);
            for y in (y0.floor().max(ay as f32) as u32)..(y1.ceil().min((ay + ah) as f32) as u32) {
                for x in columns.clone() {
                    let (cx, cy) = (x as f32 + 0.5, y as f32 + 0.5);
                    // How far into the hole the pixel's centre is, in pixels: the edges and the round corners
                    // fade over one pixel.
                    let nearest_x = cx.clamp(x0 + radius, x1 - radius);
                    let nearest_y = cy.clamp(y0 + radius, y1 - radius);
                    let from_corner = ((cx - nearest_x).powi(2) + (cy - nearest_y).powi(2)).sqrt();
                    let inside = if radius > 0.0 && from_corner > 0.0 {
                        radius - from_corner + 0.5
                    } else {
                        (cx - x0).min(x1 - cx).min(cy - y0).min(y1 - cy) + 0.5
                    };
                    let keep = 1.0 - inside.clamp(0.0, 1.0);
                    let at = (y as usize * layer.width as usize + x as usize) * 4;
                    for channel in &mut layer.pixels[at..at + 4] {
                        *channel = (f32::from(*channel) * keep) as u8;
                    }
                }
            }
        }
    }

    /// The physical-pixel area of a logical rectangle, clamped to the picture. `None` when nothing is left.
    fn physical(&self, rect: Rect) -> Option<[u32; 4]> {
        let scale = self.scale;
        let x0 = (rect.x * scale).floor().max(0.0) as u32;
        let y0 = (rect.y * scale).floor().max(0.0) as u32;
        let x1 = (((rect.x + rect.width) * scale).ceil().max(0.0) as u32).min(self.size.width);
        let y1 = (((rect.y + rect.height) * scale).ceil().max(0.0) as u32).min(self.size.height);
        (x1 > x0 && y1 > y0).then(|| [x0, y0, x1 - x0, y1 - y0])
    }
}

impl UiBackend for BlitzBackend {
    fn name(&self) -> &'static str {
        "blitz"
    }

    fn set_fonts(&mut self, fonts: &[FontAsset]) {
        self.fonts = fonts.to_vec();
        self.stale = true;
    }

    fn set_assets(&mut self, assets: &[ThemeAsset]) {
        self.pictures.set_theme(assets);
        self.stale = true;
    }

    fn set_styles(&mut self, sheets: &[StyleSheet]) {
        self.css = sheets.iter().map(|sheet| sheet.css.as_str()).collect::<Vec<_>>().join("\n");
        self.stale = true;
    }

    fn apply(&mut self, patch: &TreePatch) {
        if self.stale {
            // The document is rebuilt from the patched tree: nothing to change in the old one.
            match &mut self.tree {
                Some(tree) => patch.apply(tree),
                None => {
                    if let Some(PatchOp::Replace(tree)) = patch.ops.first() {
                        let mut tree = tree.clone();
                        TreePatch { ops: patch.ops[1..].to_vec() }.apply(&mut tree);
                        self.tree = Some(tree);
                    }
                }
            }
            self.rebuild();
            return;
        }
        // Boxes are measured against the layout as it was before this patch.
        if !matches!(self.damage, Damage::Full) {
            self.resolve();
        }
        let mut lost = Lost::default();
        for op in &patch.ops {
            match op {
                PatchOp::Replace(tree) => {
                    if let Some(root) = self.root {
                        self.note_lost(root, &mut lost);
                    }
                    self.views = None;
                    self.rails = None;
                    self.replace_root(tree);
                    self.touched.clear();
                }
                PatchOp::SetText { path, text } => {
                    let Some(id) = self.node_at(path) else { continue };
                    self.touch(id);
                    self.doc.mutate().set_node_text(id, text);
                }
                PatchOp::SetAttr { path, name, value } => {
                    let Some(id) = self.node_at(path) else { continue };
                    self.touch(id);
                    if name == "data-av-view" {
                        self.views = None;
                    }
                    if name == RAIL_ATTR {
                        self.rails = None;
                    }
                    self.doc.mutate().set_attribute(id, attr_name(name), value);
                    if name == SCROLL_KEY_ATTR {
                        self.stop_glide(id, Axis::Across);
                        self.stop_glide(id, Axis::Down);
                        self.doc.scroll_to(id, 0.0, 0.0, ScrollBehavior::Instant);
                    }
                }
                PatchOp::RemoveAttr { path, name } => {
                    let Some(id) = self.node_at(path) else { continue };
                    self.touch(id);
                    if name == "data-av-view" {
                        self.views = None;
                    }
                    if name == RAIL_ATTR {
                        self.rails = None;
                    }
                    self.doc.mutate().clear_attribute(id, attr_name(name));
                }
                PatchOp::InsertChild { path, index, node } => {
                    let Some(id) = self.node_at(path) else { continue };
                    self.views = None;
                    self.rails = None;
                    let svg =
                        self.doc.get_node(id).and_then(|n| n.element_data()).is_some_and(|e| e.name.ns == ns!(svg));
                    let built = self.build(node, svg);
                    self.touch_with(id, Some(built));
                    let before = self.doc.get_node(id).and_then(|n| n.children.get(*index).copied());
                    let mut mutator = self.doc.mutate();
                    match before {
                        Some(anchor) => mutator.insert_nodes_before(anchor, &[built]),
                        None => mutator.append_children(id, &[built]),
                    }
                }
                PatchOp::RemoveChild { path, index } => {
                    let Some(id) = self.node_at(path) else { continue };
                    let Some(child) = self.doc.get_node(id).and_then(|n| n.children.get(*index).copied()) else {
                        continue;
                    };
                    // A child that is hidden or stands apart leaves its siblings where they are.
                    match self.flow_of(child) {
                        Flow::Hidden => {}
                        Flow::Apart => {
                            if let Some(rect) = self.rect_of(child).filter(|rect| rect.width > 0.0 && rect.height > 0.0)
                            {
                                self.damage.add(Some(Self::margin(rect)));
                            }
                        }
                        Flow::InFlow => self.touch(id),
                    }
                    self.views = None;
                    self.rails = None;
                    self.note_lost(child, &mut lost);
                    self.doc.mutate().remove_and_drop_node(child);
                }
                PatchOp::ReplaceChildren { path, children } => {
                    let Some(id) = self.node_at(path) else { continue };
                    self.touch(id);
                    self.views = None;
                    self.rails = None;
                    let svg =
                        self.doc.get_node(id).and_then(|n| n.element_data()).is_some_and(|e| e.name.ns == ns!(svg));
                    let built: Vec<NodeId> = children.iter().map(|child| self.build(child, svg)).collect();
                    self.note_lost(id, &mut lost);
                    let mut mutator = self.doc.mutate();
                    mutator.remove_and_drop_all_children(id);
                    mutator.append_children(id, &built);
                }
            }
        }
        // What the pointer was on, and went away with a child that was swapped, is on the node that took its place.
        // Anything that is not an element there any more is simply let go.
        if let Some(path) = lost.hover {
            self.hover = self.node_at(&path).filter(|id| self.doc.get_node(*id).is_some_and(|n| n.is_element()));
        }
        if let Some(path) = lost.pressed {
            self.pressed = self.node_at(&path).filter(|id| self.doc.get_node(*id).is_some_and(|n| n.is_element()));
        }
        match &mut self.tree {
            Some(tree) => patch.apply(tree),
            None => {
                let mut tree = Node::Text(String::new());
                patch.apply(&mut tree);
                self.tree = Some(tree);
            }
        }
        self.unresolved = true;
    }

    fn resize(&mut self, size: Size, scale: f32) {
        let size = Size { width: size.width.max(1), height: size.height.max(1) };
        if size == self.size && (scale - self.scale).abs() < f32::EPSILON {
            return;
        }
        self.size = size;
        self.scale = scale;
        self.doc.set_viewport(Viewport::new(size.width, size.height, scale, ColorScheme::Light));
        self.renderer.resize(size.width, size.height);
        self.touched.clear();
        self.unresolved = true;
        self.damage = Damage::Full;
    }

    fn input(&mut self, input: &UiInput) -> InputResult {
        match *input {
            UiInput::PointerMove { x, y } => {
                let hit = self.move_hover(x, y);
                // A held rail drags its list along with the pointer.
                if let Some(rail) = self.rail_drag.filter(|rail| self.rail_ids().contains(rail)) {
                    self.rail_seek(rail, x, false);
                }
                // A press that began on the UI stays with the UI until the button is released.
                if hit.is_some() || self.pressed.is_some() { InputResult::consumed() } else { InputResult::pass() }
            }
            UiInput::PointerDown { x, y, button } => {
                let Some(hit) = self.move_hover(x, y) else { return InputResult::pass() };
                // A press catches a gliding list: what is pressed stays under the pointer.
                self.glides.clear();
                if button == PointerButton::Primary {
                    self.pressed = Some(hit);
                    self.pressed_click = self.click_of(hit);
                    self.touch(hit);
                    if self.doc.active_node() {
                        self.unresolved = true;
                    }
                    // A press on a rail sends its list there, and holding it drags the list.
                    self.rail_drag = self.closest_attr(hit, RAIL_ATTR).map(|(rail, _)| rail);
                    if let Some(rail) = self.rail_drag {
                        self.rail_seek(rail, x, true);
                    }
                }
                InputResult::consumed()
            }
            UiInput::PointerUp { x, y, button } => {
                let hit = self.move_hover(x, y);
                if button != PointerButton::Primary {
                    return if hit.is_some() { InputResult::consumed() } else { InputResult::pass() };
                }
                self.rail_drag = None;
                let Some(pressed) = self.pressed.take() else {
                    return if hit.is_some() { InputResult::consumed() } else { InputResult::pass() };
                };
                self.touch(pressed);
                if self.doc.unactive_node() {
                    self.unresolved = true;
                }
                // A click is a press and a release on the same element (or inside it), which still answers with the
                // click it had when pressed.
                let same = self.click_of(pressed) == self.pressed_click.take();
                let clicked =
                    hit.filter(|hit| same && (self.is_inside(*hit, pressed) || self.is_inside(pressed, *hit)));
                let actions = clicked.map(|hit| self.actions(hit, "click")).unwrap_or_default();
                InputResult { disposition: Disposition::Consumed, actions }
            }
            // Typing is the session's: the backend draws, it holds no text.
            UiInput::Char(_) | UiInput::Key(_) => InputResult::pass(),
            UiInput::PointerLeave => {
                if let Some(hover) = self.hover.take() {
                    self.touch(hover);
                }
                if self.doc.clear_hover() {
                    self.note_styles();
                    self.unresolved = true;
                }
                InputResult::pass()
            }
            UiInput::Wheel { x, y, .. }
            | UiInput::Pinch { x, y, .. }
            | UiInput::Rotate { x, y, .. }
            | UiInput::Pan { x, y, .. } => match self.element_at(x, y) {
                Some(hit) => {
                    let event = match input {
                        UiInput::Wheel { .. } => "wheel",
                        UiInput::Pinch { .. } => "pinch",
                        UiInput::Rotate { .. } => "rotate",
                        _ => "pan",
                    };
                    let actions = self.actions(hit, event);
                    // A wheel the HUD has no use for (no action, nothing that scrolls under it) is the game's: it
                    // zooms the map even with the pointer over a bar.
                    if event == "wheel" && actions.is_empty() && !self.scrolls(hit) {
                        return InputResult::pass();
                    }
                    if actions.is_empty() {
                        match *input {
                            UiInput::Wheel { dx, dy, .. } => {
                                if let Some((list, axis, delta)) = self.scroll_target(hit, dx, dy) {
                                    self.wheel_scroll(list, axis, delta);
                                }
                            }
                            // A trackpad's own deltas, momentum included, move the list as they come.
                            UiInput::Pan { dx, dy, .. } => {
                                if let Some((list, axis, delta)) = self.scroll_target(hit, dx, dy) {
                                    self.stop_glide(list, axis);
                                    self.scroll_now(list, axis, -f64::from(delta));
                                }
                            }
                            _ => {}
                        }
                    }
                    InputResult { disposition: Disposition::Consumed, actions }
                }
                None => InputResult::pass(),
            },
        }
    }

    fn hit_test(&mut self, x: f32, y: f32) -> Disposition {
        if self.pressed.is_some() || self.element_at(x, y).is_some() {
            Disposition::Consumed
        } else {
            Disposition::PassToGame
        }
    }

    fn tick(&mut self, dt: f32) -> bool {
        self.time += f64::from(dt);
        self.fresh();
        let animating = self.doc.is_animating();
        if animating {
            self.unresolved = true;
            match self.animating {
                Some(rect) => self.damage.add(Some(rect)),
                None => self.damage = Damage::Full,
            }
        } else {
            self.animating = None;
        }
        let gliding = self.tick_scroll(dt);
        animating || gliding
    }

    fn needs_paint(&self) -> bool {
        self.stale || self.unresolved || self.damage != Damage::None || !self.touched.is_empty()
    }

    fn paint(&mut self, layer: &mut UiLayer) -> bool {
        if !self.needs_paint() && layer.width == self.size.width && layer.height == self.size.height {
            return false;
        }
        let started = Instant::now();
        self.fresh();
        if self.unresolved {
            self.resolve_document();
            self.unresolved = false;
        }
        self.settle_damage();
        let resolved = Instant::now();
        let (width, height) = (self.size.width, self.size.height);
        let bytes = width as usize * height as usize * 4;
        let mut damage = std::mem::replace(&mut self.damage, Damage::None);
        if layer.width != width || layer.height != height || layer.pixels.len() != bytes {
            layer.width = width;
            layer.height = height;
            layer.pixels.clear();
            layer.pixels.resize(bytes, 0);
            damage = Damage::Full;
        }
        // The damaged boxes, clustered into a few; when they cover much of the picture a full repaint is as cheap.
        let areas: Option<Vec<[u32; 4]>> = match &damage {
            Damage::None => {
                self.stats = PaintStats { resolve: resolved - started, ..PaintStats::default() };
                layer.damage = None;
                self.painted.clear();
                return false;
            }
            Damage::Full => None,
            Damage::Rects(rects) => {
                let boxes = cluster(rects.clone());
                self.animating = boxes.iter().copied().reduce(union);
                let areas: Vec<[u32; 4]> = boxes.into_iter().filter_map(|rect| self.physical(rect)).collect();
                let covered: usize = areas.iter().map(|[_, _, w, h]| *w as usize * *h as usize).sum();
                (covered * 2 < bytes / 4).then_some(areas)
            }
        };
        let scale = f64::from(self.scale);
        let views = self.view_ids();
        let doc: &mut BaseDocument = &mut self.doc;
        let areas = match areas {
            None => {
                // The renderer keeps its scene between calls and draws over what the buffer holds. A full repaint
                // does not know what moves: the next animation frame is a full one too.
                self.animating = None;
                self.renderer.reset();
                layer.pixels.fill(0);
                self.renderer.render(
                    |scene| blitz_paint::paint_scene(scene, doc, scale, width, height, 0, 0),
                    &mut layer.pixels,
                );
                vec![[0, 0, width, height]]
            }
            Some(areas) => {
                for &[x, y, w, h] in &areas {
                    // The target is a little larger than the box (up to the picture), so one renderer serves boxes
                    // of many sizes; only the box itself is copied out.
                    let target =
                        (w.next_multiple_of(PATCH_STEP.0).min(width), h.next_multiple_of(PATCH_STEP.1).min(height));
                    if self.patch_size == target {
                        self.patch_renderer.reset();
                    } else {
                        self.patch_renderer.resize(target.0, target.1);
                        self.patch_size = target;
                    }
                    self.patch_pixels.clear();
                    self.patch_pixels.resize(target.0 as usize * target.1 as usize * 4, 0);
                    // The document is painted moved up and left, so that the box's corner is the target's.
                    let shift = kurbo::Affine::translate((-f64::from(x), -f64::from(y)));
                    let view = kurbo::Rect::new(0.0, 0.0, f64::from(target.0), f64::from(target.1));
                    self.patch_renderer.render(
                        |scene| {
                            let mut moved = shift::Shifted { scene, shift, view };
                            blitz_paint::paint_scene(&mut moved, doc, scale, x + target.0, y + target.1, 0, 0);
                        },
                        &mut self.patch_pixels,
                    );
                    let (row, stride) = (w as usize * 4, target.0 as usize * 4);
                    for line in 0..h as usize {
                        let to = ((y as usize + line) * width as usize + x as usize) * 4;
                        layer.pixels[to..to + row]
                            .copy_from_slice(&self.patch_pixels[line * stride..line * stride + row]);
                    }
                }
                areas
            }
        };
        let union = areas
            .iter()
            .copied()
            .reduce(|a, b| {
                let (x0, y0) = (a[0].min(b[0]), a[1].min(b[1]));
                let (x1, y1) = ((a[0] + a[2]).max(b[0] + b[2]), (a[1] + a[3]).max(b[1] + b[3]));
                [x0, y0, x1 - x0, y1 - y0]
            })
            .unwrap_or([0, 0, width, height]);
        for &area in &areas {
            self.punch_views(&views, layer, area);
        }
        layer.damage = Some(union);
        self.stats = PaintStats {
            resolve: resolved - started,
            raster: resolved.elapsed(),
            area: union,
            full: union == [0, 0, width, height],
        };
        self.painted = areas;
        true
    }

    fn view_regions(&mut self) -> Vec<Region> {
        self.resolve();
        let ids = self.view_ids();
        ids.iter()
            .filter(|id| self.is_shown(**id))
            .filter_map(|id| {
                let name = self.doc.get_node(*id)?.attr(LocalName::from("data-av-view"))?.to_owned();
                Some(Region { name, rect: self.rect_of(*id)? })
            })
            .collect()
    }

    fn backdrop_regions(&mut self) -> Vec<Region> {
        self.resolve();
        let Ok(ids) = self.doc.query_selector_all(".av-root *") else { return Vec::new() };
        ids.iter()
            .filter_map(|id| {
                let effect = self.doc.resolved_style_value(*id, "backdrop-filter");
                (!effect.is_empty() && effect != "none").then_some(())?;
                Some(Region { name: effect, rect: self.rect_of(*id)? })
            })
            .collect()
    }

    fn query(&mut self, selector: &str) -> Vec<QueryNode> {
        self.resolve();
        let Ok(ids) = self.doc.query_selector_all(selector) else { return Vec::new() };
        ids.iter().filter_map(|id| self.describe(*id)).collect()
    }

    fn anchor_at(&mut self, x: f32, y: f32) -> Option<(String, Rect)> {
        let hit = self.element_at(x, y)?;
        let (id, name) = self.closest_attr(hit, "data-anchor")?;
        Some((name, self.rect_of(id)?))
    }

    fn caret_at(&mut self, x: f32, y: f32) -> Option<usize> {
        let hit = self.element_at(x, y)?;
        let (field, _) = self.closest_attr(hit, "data-field")?;
        let line = self.find_attr(field, "data-text")?;
        let line_box = self.rect_of(line)?;
        if x <= line_box.x {
            return Some(0);
        }
        // The line's text boxes follow each other; the placeholder is not text of the field.
        let mut before = 0;
        for &part in &self.doc.get_node(line)?.children {
            let node = self.doc.get_node(part)?;
            let class = node.attr(LocalName::from("class")).unwrap_or_default();
            if !class.split_whitespace().any(|name| name == "q") {
                continue;
            }
            let (text, rect) = (node.text_content(), self.rect_of(part)?);
            if x < rect.x + rect.width && x < line_box.x + line_box.width {
                let (_, byte) = self.doc.find_text_position(x.max(rect.x), rect.center().1)?;
                return Some(before + text.char_indices().take_while(|(at, _)| *at < byte).count());
            }
            before += text.chars().count();
        }
        Some(before)
    }

    fn show_caret(&mut self, on: bool) -> bool {
        self.resolve();
        let Ok(ids) = self.doc.query_selector_all("[data-caret]") else { return false };
        let mut changed = false;
        for id in ids.to_vec() {
            let Some(node) = self.doc.get_node(id) else { continue };
            if node.attr(LocalName::from("data-off")).is_some() == on {
                self.touch(id);
                if on {
                    self.doc.mutate().clear_attribute(id, attr_name("data-off"));
                } else {
                    self.doc.mutate().set_attribute(id, attr_name("data-off"), "");
                }
                self.unresolved = true;
                changed = true;
            }
            // A text longer than its line scrolls only as far as it takes to keep the caret in sight, as a native
            // field does: a caret moving inside the line leaves the text where it is.
            let Some((line, _)) = self.closest_attr(id, "data-text") else { continue };
            self.resolve();
            let (Some(caret), Some(view)) = (self.rect_of(id), self.rect_of(line)) else { continue };
            let Some((offset, room)) = self
                .doc
                .get_node(line)
                .map(|node| (node.scroll_offset().x, f64::from(node.final_layout().scroll_width())))
            else {
                continue;
            };
            // Where the caret is in the text, whatever the line is scrolled to now.
            let at = f64::from(caret.x - view.x) + offset;
            let (shown, wide) = (f64::from(view.width), f64::from(caret.width));
            let target = if at < offset {
                at
            } else if at + wide > offset + shown {
                at + wide - shown
            } else {
                offset
            };
            let target = target.clamp(0.0, room);
            if (target - offset).abs() >= 0.5 {
                self.doc.scroll_to(line, target, 0.0, ScrollBehavior::Instant);
                self.damage.add(Some(Self::margin(view)));
                changed = true;
            }
        }
        changed
    }

    fn hover_tip(&mut self) -> Option<HoverTip> {
        self.resolve();
        let mut at = self.hover;
        while let Some(id) = at {
            let node = self.doc.get_node(id)?;
            if let Some(text) = node.attr(LocalName::from("title")).map(str::trim).filter(|text| !text.is_empty()) {
                return Some(HoverTip { text: text.to_owned(), rect: self.rect_of(id)? });
            }
            if Some(id) == self.root {
                return None;
            }
            at = node.parent;
        }
        None
    }
}

#[cfg(test)]
mod css_tests {
    use super::harden_css;

    #[test]
    fn no_spelling_of_the_closing_tag_survives() {
        for tag in ["</style>", "</STYLE>", "</Style >", "</sTyLe"] {
            let css = format!("a {{ content: \"{tag}<script>\"; }}");
            let hard = harden_css(&css);
            assert!(!hard.to_ascii_lowercase().contains("</style"), "{hard}");
            assert!(hard.contains("<\\/"), "{hard}");
        }
    }

    #[test]
    fn import_rules_are_disarmed_however_they_are_written() {
        for rule in [
            "@import \"x.css\";",
            "@IMPORT url(http://h/x.css);",
            "@\\69mport 'x';",
            "@\\000049 MPORT 'x';",
            "@i\\mport 'x';",
            "/* a */@layer theme { @import 'x'; }",
        ] {
            let hard = harden_css(rule);
            assert!(hard.contains("@-av-no-"), "{rule} -> {hard}");
        }
    }

    #[test]
    fn other_css_is_left_alone() {
        let css = "@layer theme { @media (min-width: 1px) { a::after { content: \"é@ </p>\"; } } } @";
        assert_eq!(harden_css(css), css);
    }
}
