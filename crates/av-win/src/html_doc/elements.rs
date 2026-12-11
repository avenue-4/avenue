//! The element tree of the HTML document. Rather than a class hierarchy with subclasses told apart by an object-type tag, this is one struct holding the type code, the children of container elements and per-class data.
//! Layout, drawing, `PostLayout` and the mouse handlers are implemented separately, not in this module.

use framework::cast::*;
use framework::math::Rect;

use super::shared::{Length, html_advance, html_is_space, set_color, string_left_equals, string_left_equals_n};

/// The object type, as each constructor writes it.
pub mod obj {
    pub const BODY: i32 = 0;
    pub const TEXT: i32 = 1;
    pub const HEADING: i32 = 2;
    pub const IMG: i32 = 3;
    pub const ANCHOR: i32 = 4;
    pub const HR: i32 = 5;
    pub const UL: i32 = 6;
    pub const OL: i32 = 7;
    pub const DL: i32 = 8;
    pub const DT: i32 = 9;
    pub const DD: i32 = 10;
    pub const LINK: i32 = 11;
    pub const LIST_ITEM: i32 = 12;
    pub const TABLE: i32 = 14;
    pub const TR: i32 = 15;
    pub const TD: i32 = 16;
    pub const TH: i32 = 17;
    pub const DIV: i32 = 19;
    pub const BLOCKQUOTE: i32 = 20;
    pub const P: i32 = 21;
    pub const BR: i32 = 22;
    pub const MAP: i32 = 23;
    pub const AREA: i32 = 24;
    pub const FORM: i32 = 28;
    pub const INPUT: i32 = 29;
    pub const SELECT: i32 = 30;
    pub const OPTION: i32 = 31;
    pub const META: i32 = 33;
    pub const BLINK: i32 = 34;
    pub const SPAN: i32 = 35;
}

/// A font the host's FontSysInterface handed out (FontInterface*), as the document uses it.
pub type FontHandle = std::rc::Rc<dyn HtmlFont>;
/// A bitmap (BufferInterface*) of an IMG, a bullet or the BODY background.
pub type BufferHandle = std::rc::Rc<dyn crate::draw::BufferInterface>;

/// The font interface that layout and drawing call. The game's fonts are [`GameFont`]; tests supply their own.
pub trait HtmlFont {
    /// Sets a text style on or off (`set_style(style, on)`).
    fn set_style(&self, style: u32, on: bool);
    /// Returns the line height (`line_height()`).
    fn line_height(&self) -> i32;
    /// Returns the character height, called with zeros for both arguments (`char_height`).
    fn char_height(&self) -> i32;
    /// Returns the size above the baseline (`above_baseline()`).
    fn above_baseline(&self) -> i32;
    /// Returns how many words of the text fit in the width (`words_to_fit`), called with zeros for
    /// the last two arguments.
    fn words_to_fit(&self, text: &[u8], width: u32) -> u32;
    /// Returns how many characters of the text fit in the width (`chars_to_fit`), and stores the
    /// count through the out argument.
    fn chars_to_fit(&self, text: &[u8], width: u32, out: &mut u32) -> u32;
    /// Returns the width of the text (`string_width`).
    fn string_width(&self, text: &[u8]) -> i32;
    /// Draws one line of text (`draw_text_line`) to the target at x, y, with the given text,
    /// colour, flags and clip; the last argument is 0.
    #[allow(clippy::too_many_arguments)]
    fn draw_text_line(
        &self,
        target: &std::rc::Rc<dyn crate::draw::BufferInterface>,
        x: i32,
        y: i32,
        text: &[u8],
        color: u32,
        flags: u32,
        clip: Option<&Rect>,
    );
}

/// A shared, reference-counted handle to a game font.
pub struct GameFont(pub std::rc::Rc<dyn crate::draw::FontInterface>);

impl HtmlFont for GameFont {
    fn set_style(&self, style: u32, on: bool) {
        self.0.set_style(style.cast_signed(), on);
    }
    fn line_height(&self) -> i32 {
        self.0.get_line_height()
    }
    fn char_height(&self) -> i32 {
        self.0.char_height(&[])
    }
    fn above_baseline(&self) -> i32 {
        self.0.get_size_above_baseline()
    }
    fn words_to_fit(&self, text: &[u8], width: u32) -> u32 {
        let mut out = 0;
        self.0.calculate_words_to_fit_in_width(text, width, &mut out, 0)
    }
    fn chars_to_fit(&self, text: &[u8], width: u32, out: &mut u32) -> u32 {
        self.0.calculate_chars_to_fit_in_width(text, width, out)
    }
    fn string_width(&self, text: &[u8]) -> i32 {
        self.0.get_string_width(text)
    }
    fn draw_text_line(
        &self,
        target: &std::rc::Rc<dyn crate::draw::BufferInterface>,
        x: i32,
        y: i32,
        text: &[u8],
        color: u32,
        flags: u32,
        clip: Option<&Rect>,
    ) {
        self.0.draw_text_line(target, x, y, text, color, flags, clip, None);
    }
}

/// What the document asks of the framework while it parses: `GS()` for colours,
/// FontSysInterface/FontInterface for the text segments, WWWSystem for images, URL for links, and
/// the owning window. The app installs the real services; tests a recorder.
pub trait HtmlEnv {
    /// Converts an RGB value to the native colour value (`rgb_to_native`).
    fn rgb_to_native(&self, r: u8, g: u8, b: u8) -> u32;
    /// Gets a font from a list of names, with type, size, style and share flag (`font_acquire`).
    fn font_acquire(&self, names: &[u8], font_type: u32, size: u32, style: u32, share: bool) -> Option<FontHandle>;
    /// Resolves `href` against `base` to produce the full URL.
    fn full_url(&self, href: &[u8], base: &[u8]) -> Vec<u8>;
    /// WWWSystemInterface: the URL was visited (`ParseA` picks the visited link colour).
    fn is_visited(&self, _url: &[u8]) -> bool {
        false
    }
    /// The window is told the new base URL through `window_base_url`.
    fn window_base_url(&self, _url: &[u8]) {}
    /// Requests a download of `url` for the element `id` (an IMG or a BODY background). The resulting buffer is delivered back through `SetBitmap`.
    fn request_image(&self, _id: u32, _url: &[u8]) {}
    /// The buffer drawn for a new bullet of a given style, size and colour: created from the graphics system, filled with the body background (or 192,192,192) and a circle or square.
    fn create_bullet_buffer(
        &self,
        _style: i32,
        _size: u32,
        _color: u32,
        _bg: Option<(u8, u8, u8)>,
    ) -> Option<BufferHandle> {
        None
    }

    /// DrawBltStretch(dst, src, srcRect, dstRect, clip) (`cHTMLIMG::DrawGivenScreenRect` when
    /// the bitmap is not the element's size). The default is a plain Blt; the game installs
    /// the graphic library's stretch.
    fn blt_stretch(
        &self,
        dst: &std::rc::Rc<dyn crate::draw::BufferInterface>,
        src: &std::rc::Rc<dyn crate::draw::BufferInterface>,
        src_rect: &Rect,
        dst_rect: &Rect,
        clip: Option<&Rect>,
    ) -> bool {
        dst.blt(&**src, src_rect, dst_rect, clip)
    }
    /// Millisecond system time, used for the blinking text effect.
    fn millisecond_time(&self) -> u32 {
        framework::time::Time::get_millisecond_system_time()
    }
}

/// The font attributes: a face list, then the values copied when a font is pushed.
#[derive(Default, Debug, Clone, PartialEq)]
pub struct FontAttributes {
    /// A string holding the list of font faces, such as "Arial,Helvetica".
    pub face_list: Vec<u8>,
    /// 1 is the default variable-width font, 2 is the default fixed-width font, anything else is
    /// passed on.
    pub font_type: i32,
    /// How large the glyphs are.
    pub size: u32,
    /// The colour, in the native format.
    pub color: u32,
    /// Style bits: 1 bold, 2 italic, 4 underline, 8 strike.
    pub flags: u32,
    /// Whether the text is preformatted, keeping newlines.
    pub pre: bool,
    /// Whether the colour is a link colour, which a later call can change.
    pub link_color: bool,
}

/// cHTMLTextSegment (136 bytes).
#[derive(Default, Clone)]
pub struct TextSegment {
    /// Characters with entities decoded and whitespace fixed.
    pub text: Vec<u8>,
    /// The font handle, if set.
    pub font: Option<FontHandle>,
    /// The colour, in the native format.
    pub color: u32,
    /// Whether the text is preformatted.
    pub pre: bool,
    /// Whether the colour is a link colour.
    pub link_color: bool,
    /// The output style, as a number.
    pub output_style: i32,
    /// The first byte of the text not yet laid out (layout).
    pub pos: std::cell::Cell<i32>,
    /// The number of bytes fitted in the line (layout).
    pub fit: std::cell::Cell<i32>,
    /// The line rectangles (layout), a list of render areas.
    pub rects: std::cell::RefCell<Vec<RenderArea>>,
}

/// `cHTMLTextSegment::tRenderAreaInfo` (24 bytes): the document rect of one line and the bytes
/// of the text it shows.
/// Outcome of hit-testing a point against an element tree.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PickResult {
    /// The point lies outside the element.
    Miss,
    /// The point hits an element that cannot be selected.
    Unselectable,
    /// The point hits the selectable element with this id.
    Hit(u32),
}

#[derive(Default, Clone, Copy, Debug, PartialEq)]
pub struct RenderArea {
    pub rect: Rect,
    /// The first byte of the area.
    pub start: i32,
    /// The number of bytes.
    pub len: i32,
}

/// `cHTMLTABLE::ColumnInfo` (28 bytes).
#[derive(Default, Clone, Copy, Debug, PartialEq)]
pub struct ColumnInfo {
    /// Minimum width.
    pub min: i32,
    /// Maximum width.
    pub max: i32,
    /// The largest fixed (WIDTH=n) cell width.
    pub fixed_max: i32,
    /// The smallest fixed cell width (starts as the available width).
    pub fixed_min: i32,
    /// The width given to the column.
    pub width: i32,
    /// The column's left x.
    pub x: i32,
    /// max - min
    pub slack: i32,
}

/// The layout state of a table: the columns, the row heights, and the row
/// tops.
#[derive(Default, Clone, Debug)]
pub struct TableLayout {
    pub cols: Vec<ColumnInfo>,
    pub row_heights: Vec<i32>,
    pub row_tops: Vec<i32>,
}

/// The class-specific part of an element.
#[derive(Default, Clone)]
pub enum ElementData {
    #[default]
    None,
    /// A list item with a hanging indent. It shares type 12 with a regular list item and is built by the LI parser.
    HangingIndent,
    /// The body: background colour, link, vlink, alink, bitmap,
    /// fixed background.
    Body {
        bgcolor: Option<u32>,
        link: u32,
        vlink: u32,
        alink: u32,
        bitmap: Option<BufferHandle>,
        fixed_background: bool,
    },
    Text(TextSegment),
    /// The HTML anchor element, with its HREF, absolute HREF and NAME.
    Anchor {
        href: Option<Vec<u8>>,
        href_absolute: Option<Vec<u8>>,
        name: Option<Vec<u8>>,
    },
    /// The HTML image element: its bitmap, ALT text, width, height, alignment and style.
    Img {
        bitmap: Option<BufferHandle>,
        alt: Option<Vec<u8>>,
        width: u32,
        height: u32,
        align: i32,
        output_style: i32,
    },
    /// The horizontal rule element: its alignment, size and width. The width is a percentage.
    Hr {
        align: i32,
        size: u32,
        width: u32,
        percent: u32,
    },
    /// The list element, with its list number.
    List {
        number: i32,
    },
    /// The table element: its border, width, cell padding, cell spacing, background colour,
    /// and whether it has a background, and its rows.
    Table {
        border: u32,
        width: Length,
        cellpadding: Length,
        cellspacing: Length,
        bgcolor: u32,
        has_bgcolor: bool,
        rows: Vec<usize>,
        layout: std::cell::RefCell<TableLayout>,
    },
    /// The table row element: its cells, its background colour, and whether it has a background.
    Tr {
        cells: Vec<usize>,
        bgcolor: u32,
        has_bgcolor: bool,
    },
    /// The table cell element: its vertical alignment, width, background colour, whether it has
    /// a background, and whether it is nowrap.
    Td {
        valign: i32,
        width: Length,
        bgcolor: u32,
        has_bgcolor: bool,
        nowrap: bool,
    },
    /// The image map element, with its name.
    Map {
        name: Option<Vec<u8>>,
    },
    /// The image map area element, with its shape.
    Area {
        shape: i32,
    },
    /// The meta element: its NAME, CONTENT and HTTP-EQUIV attributes.
    Meta {
        name: Option<Vec<u8>>,
        content: Option<Vec<u8>>,
        http_equiv: Option<Vec<u8>>,
    },
    /// The link element: its TITLE, whether it is a forward link (no REV), its HREF and its
    /// absolute HREF.
    Link {
        title: Option<Vec<u8>>,
        forward: bool,
        href: Option<Vec<u8>>,
        href_absolute: Option<Vec<u8>>,
    },
}

/// The HTML element: its type, its draw-rect flag (`has_draw_rect`), its draw rect (`draw_rect`),
/// the children of a container element, and the class data.
#[derive(Default, Clone)]
pub struct HTMLElement {
    pub obj_type: i32,
    /// unique id inside the document (the original's pointer identity: anchors, images)
    pub id: u32,
    /// Whether the draw rect is set (interior mutability: the layout runs on a shared tree, as
    /// the original's inline list holds pointers to elements its callers also walk).
    pub has_draw_rect: std::cell::Cell<bool>,
    /// Whether the element has been laid out.
    pub laid_out: std::cell::Cell<bool>,
    /// The area it is drawn into, in document coordinates.
    pub draw_rect: std::cell::Cell<Rect>,
    pub container: bool,
    pub children: Vec<HTMLElement>,
    pub data: ElementData,
}

impl HTMLElement {
    /// Creates a bare element with only its type set and no rectangle.
    pub fn new(obj_type: i32) -> Self {
        HTMLElement { obj_type, ..Default::default() }
    }

    /// cHTMLContainerElement: an element with the children vector (the subclasses
    /// cHTMLP, cHTMLDIV, cHTMLHeading, ... only change the display side).
    pub fn container(obj_type: i32) -> Self {
        HTMLElement { obj_type, container: true, ..Default::default() }
    }

    /// Creates a body with the link, visited-link and active-link colours set and no background.
    pub fn body(link: u32, vlink: u32, alink: u32) -> Self {
        let mut e = Self::container(obj::BODY);
        e.data = ElementData::Body { bgcolor: None, link, vlink, alink, bitmap: None, fixed_background: false };
        e
    }

    /// Creates an anchor of type 4 with no HREF or NAME.
    pub fn anchor() -> Self {
        let mut e = Self::container(obj::ANCHOR);
        e.data = ElementData::Anchor { href: None, href_absolute: None, name: None };
        e
    }

    /// Creates an IMG of type 3 with align 4 (bottom).
    pub fn img() -> Self {
        let mut e = Self::new(obj::IMG);
        e.data = ElementData::Img { bitmap: None, alt: None, width: 0, height: 0, align: 4, output_style: 0 };
        e
    }

    /// Creates a list of the given object type with the given number.
    pub fn list(obj_type: i32, number: i32) -> Self {
        let mut e = Self::container(obj_type);
        e.data = ElementData::List { number };
        e
    }

    /// Creates a table of type 14 whose three lengths are of kind 2.
    pub fn table() -> Self {
        let mut e = Self::container(obj::TABLE);
        let l = Length { percent: 2, value: 0 };
        e.data = ElementData::Table {
            border: 0,
            width: l,
            cellpadding: l,
            cellspacing: l,
            bgcolor: 0,
            has_bgcolor: false,
            rows: Vec::new(),
            layout: std::cell::RefCell::default(),
        };
        e
    }

    /// Creates a table cell of type 16 with valign 0 and a width of kind 2.
    pub fn td() -> Self {
        let mut e = Self::container(obj::TD);
        e.data = ElementData::Td {
            valign: 0,
            width: Length { percent: 2, value: 0 },
            bgcolor: 0,
            has_bgcolor: false,
            nowrap: false,
        };
        e
    }

    /// Creates a link of type 11 with forward set.
    pub fn link() -> Self {
        let mut e = Self::new(obj::LINK);
        e.data = ElementData::Link { title: None, forward: true, href: None, href_absolute: None };
        e
    }

    /// Creates a META element of type 33.
    pub fn meta() -> Self {
        let mut e = Self::new(obj::META);
        e.data = ElementData::Meta { name: None, content: None, http_equiv: None };
        e
    }

    /// Reports whether this element holds children. Each element kind answers for itself.
    pub fn is_container(&self) -> bool {
        self.container
    }

    /// Appends the element to a container's children. On non-container elements, insertion does nothing.
    pub fn insert(&mut self, e: HTMLElement) {
        if self.container {
            self.children.push(e);
        }
    }

    /// The number of children (`(f28 - f20) >> 3`).
    pub fn child_count(&self) -> usize {
        self.children.len()
    }

    /// Adds a rectangle to the element's draw area. An empty rectangle is ignored; the first real one sets the area and later ones grow the union.
    pub fn add_draw_rect(&self, r: &Rect) {
        if r.right <= r.left || r.bottom <= r.top {
            return;
        }
        if self.has_draw_rect.get() {
            let mut dr = self.draw_rect.get();
            let d = &mut dr;
            d.left = if d.left < r.left { d.left } else { r.left };
            d.top = if d.top < r.top { d.top } else { r.top };
            d.right = if d.right > r.right { d.right } else { r.right };
            d.bottom = if d.bottom > r.bottom { d.bottom } else { r.bottom };
            self.draw_rect.set(dr);
        } else {
            self.draw_rect.set(*r);
            self.has_draw_rect.set(true);
        }
    }

    /// Whether the element can be selected. An anchor is selectable when it has an HREF or an absolute HREF; an AREA and the base element are never selectable.
    pub fn selectable(&self) -> bool {
        match &self.data {
            ElementData::Anchor { href, href_absolute, .. } => href.is_some() || href_absolute.is_some(),
            _ => false,
        }
    }

    /// Hit-tests the point `(x, y)` against this element and its children.
    ///
    /// A container forwards to its children in order: a selectable hit below wins, and an
    /// unselectable hit is promoted to this container when the container itself is selectable.
    /// Text segments only count as hit inside one of their laid-out line rectangles.
    pub fn pick(&self, x: i32, y: i32) -> PickResult {
        let r = &self.draw_rect.get();
        if r.left > x || r.top > y || r.right <= x || r.bottom <= y {
            return PickResult::Miss;
        }
        if self.container {
            for c in &self.children {
                match c.pick(x, y) {
                    PickResult::Hit(id) => return PickResult::Hit(id),
                    PickResult::Unselectable if self.selectable() => return PickResult::Hit(self.id),
                    PickResult::Unselectable => return PickResult::Unselectable,
                    PickResult::Miss => {}
                }
            }
            return PickResult::Miss;
        }
        if let ElementData::Text(t) = &self.data
            && !t
                .rects
                .borrow()
                .iter()
                .map(|a| a.rect)
                .any(|q| q.left <= x && q.top <= y && q.right > x && q.bottom > y)
        {
            return PickResult::Miss;
        }
        if !self.selectable() {
            return PickResult::Unselectable;
        }
        PickResult::Hit(self.id)
    }

    /// Sets the link colour. A container passes it to each child; a text segment adopts it only when its own colour is a link colour.
    pub fn set_link_color(&mut self, c: u32) {
        if self.container {
            for ch in &mut self.children {
                ch.set_link_color(c);
            }
            return;
        }
        if let ElementData::Text(t) = &mut self.data
            && t.link_color
        {
            t.color = c;
        }
    }

    /// `OutputStyle`: the output style of an image, and of a text segment (`output_style`).
    pub fn output_style(&self) -> i32 {
        match &self.data {
            ElementData::Img { output_style, .. } => *output_style,
            ElementData::Text(t) => t.output_style,
            _ => 0,
        }
    }

    /// Returns (ascent, height) for the image, depending on its alignment.
    pub fn img_get_height(&self) -> (i32, i32) {
        if let ElementData::Img { height, align, .. } = &self.data {
            let h = *height;
            let a = match *align {
                2 => 0,
                3 => h >> 1,
                _ => h,
            };
            return (a.cast_signed(), h.cast_signed());
        }
        (0, 0)
    }

    /// Stores the image buffer. A width or height of 0 is replaced by the buffer's own dimension; `size` gives the buffer's width and height. Returns true when the size changed.
    pub fn img_set_bitmap(&mut self, buf: Option<BufferHandle>, size: (u32, u32)) -> bool {
        if let ElementData::Img { bitmap, width, height, .. } = &mut self.data {
            let (w0, h0) = (*width, *height);
            let has = buf.is_some();
            *bitmap = buf;
            if !has {
                return false;
            }
            if *width == 0 {
                *width = size.0;
            }
            if *height == 0 {
                *height = size.1;
            }
            return w0 != *width || h0 != *height;
        }
        false
    }

    /// Sets the body's background buffer.
    pub fn body_set_bitmap(&mut self, buf: Option<BufferHandle>) {
        if let ElementData::Body { bitmap, .. } = &mut self.data {
            *bitmap = buf;
        }
    }

    /// Visits the tree depth first (the order of the children vectors).
    pub fn walk<'a>(&'a self, f: &mut dyn FnMut(&'a HTMLElement)) {
        f(self);
        for c in &self.children {
            c.walk(f);
        }
    }

    /// The element with id `id`.
    pub fn find(&self, id: u32) -> Option<&HTMLElement> {
        if self.id == id {
            return Some(self);
        }
        self.children.iter().find_map(|c| c.find(id))
    }

    /// The element with id `id`, mutable.
    pub fn find_mut(&mut self, id: u32) -> Option<&mut HTMLElement> {
        if self.id == id {
            return Some(self);
        }
        self.children.iter_mut().find_map(|c| c.find_mut(id))
    }
}

/// Colour setters for the body's link, active-link and visited-link colours, and for table, row and cell backgrounds. The colour starts as opaque black, the given colour is applied, and the native value is returned.
pub fn native_color(env: &dyn HtmlEnv, s: &[u8]) -> u32 {
    let mut c = 0xff00_0000u32;
    set_color(s, &mut c);
    env.rgb_to_native((c >> 16).trunc::<u8>(), (c >> 8).trunc::<u8>(), c.trunc::<u8>())
}

/// Normalises whitespace in a text segment. When not preformatted, each run of `HTMLIsSpace` characters becomes one ' '. When preformatted, a CRLF pair, a lone CR and a lone LF all become LF, and everything else is kept.
pub fn fix_text_segment_whitespace(s: &mut Vec<u8>, pre: bool) {
    let src = std::mem::take(s);
    let n = src.len().trunc::<i32>();
    if pre {
        let mut start = 0usize;
        let mut i = 0usize;
        let n = src.len();
        while i < n {
            match src[i] {
                b'\n' => {
                    s.extend_from_slice(&src[start..i]);
                    s.push(b'\n');
                    i += 1;
                    start = i;
                }
                b'\r' => {
                    s.extend_from_slice(&src[start..i]);
                    s.push(b'\n');
                    start = i + 1;
                    if start < n && src[i + 1] == b'\n' {
                        start = i + 2;
                    }
                    i = start;
                }
                _ => i += 1,
            }
        }
        s.extend_from_slice(&src[start.min(n)..]);
    } else {
        let mut i = 0i32;
        while i < n {
            if html_is_space(&src, i) {
                i = html_advance(&src, i);
                while i < n && html_is_space(&src, i) {
                    i = html_advance(&src, i);
                }
                s.push(b' ');
            } else {
                let mut j = html_advance(&src, i);
                while j < n && !html_is_space(&src, j) {
                    j = html_advance(&src, j);
                }
                let a = (i.wrap::<usize>()).min(src.len());
                let take = ((src.len() - a).wrap::<i64>()).min(i64::from(j - i)).max(0).wrap::<usize>();
                s.extend_from_slice(&src[a..a + take]);
                i = j;
            }
        }
    }
}

/// Decodes HTML entities. Each `&name;` becomes the escape string looked up for that name, and `&#N;` / `&#xN;` becomes the Latin-1 character N, encoded as UTF-8. A '&' with no later ';' ends decoding, and the rest is copied unchanged. The name runs from the character after the '&' up to the ';'.
pub fn decode_entities(src: &[u8]) -> Vec<u8> {
    let mut rest = src.to_vec();
    let mut out = Vec::new();
    let mut amp = rest.iter().position(|&c| c == b'&');
    while let Some(a) = amp {
        if a != 0 {
            out.extend_from_slice(&rest[..a]);
            rest.drain(..a);
        }
        let Some(semi) = rest.iter().position(|&c| c == b';') else { break };
        let n = semi.wrapping_sub(1).min(rest.len().saturating_sub(1));
        let name = rest[1..=n].to_vec();
        let rep = if string_left_equals(&name, b'#') {
            let (skip, radix) = if string_left_equals_n(&name, 2, b"#x") || string_left_equals_n(&name, 2, b"#X") {
                (2, 16)
            } else {
                (1, 10)
            };
            let v = strtoul(&name[skip.min(name.len())..], radix).trunc::<u8>();
            let mut b = [0u8; 4];
            (v as char).encode_utf8(&mut b).as_bytes().to_vec()
        } else {
            super::document::get_string_for_escape(&name)
        };
        out.extend_from_slice(&rep);
        rest.drain(..(semi + 1).min(rest.len()));
        amp = rest.iter().position(|&c| c == b'&');
    }
    out.extend_from_slice(&rest);
    out
}

/// libc `strtoul(s, 0, radix)` (leading spaces, optional sign, digits; wraps like the C
/// unsigned long).
fn strtoul(s: &[u8], radix: u32) -> u64 {
    let mut i = 0;
    while i < s.len() && (s[i] == b' ' || (9..=13).contains(&s[i])) {
        i += 1;
    }
    let mut neg = false;
    if i < s.len() && (s[i] == b'+' || s[i] == b'-') {
        neg = s[i] == b'-';
        i += 1;
    }
    if radix == 16 && i + 1 < s.len() && s[i] == b'0' && (s[i + 1] | 0x20) == b'x' {
        i += 2;
    }
    let mut v: u64 = 0;
    while i < s.len() {
        let Some(d) = (s[i] as char).to_digit(radix) else { break };
        v = v.wrapping_mul(u64::from(radix)).wrapping_add(u64::from(d));
        i += 1;
    }
    if neg { v.wrapping_neg() } else { v }
}

/// Picks the font for a text segment. With a face list, each comma-separated name is tried in turn (style 0). If none is found, or there is no list: type 1 uses the default variable-width face, type 2 uses the default fixed-width face, and any other type uses the type itself with an empty name.
/// `faces` holds the document's default variable-width and fixed-width face names.
pub fn get_font(env: &dyn HtmlEnv, fa: &FontAttributes, faces: (&[u8], &[u8])) -> Option<FontHandle> {
    if !fa.face_list.is_empty() {
        let s = &fa.face_list;
        let mut start = 0usize;
        let mut comma = s.iter().position(|&c| c == b',').unwrap_or(usize::MAX);
        loop {
            let end = if comma < s.len() { comma } else { s.len() };
            let name = &s[start.min(end)..end];
            if let Some(f) = env.font_acquire(name, 0, fa.size, fa.flags, true) {
                return Some(f);
            }
            if end >= s.len() {
                break;
            }
            start = end + 1;
            comma = s[start.min(s.len())..].iter().position(|&c| c == b',').map_or(usize::MAX, |i| i + start);
        }
    }
    if fa.font_type & 1 != 0 {
        env.font_acquire(faces.0, 0, fa.size, fa.flags, true)
    } else if fa.font_type & 2 != 0 {
        env.font_acquire(faces.1, 0, fa.size, fa.flags, true)
    } else {
        env.font_acquire(b"", fa.font_type.cast_unsigned(), fa.size, fa.flags, true)
    }
}

/// Creates a text segment. Entities are decoded and whitespace is normalised, then the font is acquired and its style is cleared and set to the flags.
pub fn text_segment(
    env: &dyn HtmlEnv,
    text: &[u8],
    fa: &FontAttributes,
    faces: (&[u8], &[u8]),
    output_style: i32,
) -> HTMLElement {
    let mut t = decode_entities(text);
    fix_text_segment_whitespace(&mut t, fa.pre);
    let font = get_font(env, fa, faces);
    // the original calls through the returned pointer without a null check
    if let Some(f) = &font {
        f.set_style(u32::MAX, false);
        f.set_style(fa.flags, true);
    }
    let mut e = HTMLElement::new(obj::TEXT);
    e.data = ElementData::Text(TextSegment {
        text: t,
        font,
        color: fa.color,
        pre: fa.pre,
        link_color: fa.link_color,
        output_style,
        ..Default::default()
    });
    e
}
