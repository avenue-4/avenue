//! The recursive-descent parser: from `parse_sgml_elements` down to the per-tag parse functions, building the element tree in `elements`.
//! Each parse function reads the current token, dispatches on the FIRST sets in `tables`, and pushes back a token it does not own by setting `token_pushed_back`. Return values are booleans.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use super::document::{HTMLDocument, make_upper};
use super::elements::{
    BufferHandle, ElementData, FontAttributes, HTMLElement, HtmlEnv, native_color, obj, text_segment,
};
use super::shared::{convert_to_uint, set_color, set_length, set_pixels, string_left_equals};
use super::tables::*;
use framework::cast::*;

/// The default font size table, applied by the constructor.
pub const DEFAULT_FONT_SIZES: [u32; 7] = [8, 10, 12, 14, 18, 24, 36];
/// Font type, size and flags for header levels H1 to H6.
pub const HEADER_FONT_TYPE: [i32; 6] = [9, 9, 9, 9, 9, 9];
pub const HEADER_FONT_SIZE: [u32; 6] = [40, 32, 28, 24, 20, 16];
pub const HEADER_FONT_FLAGS: [u32; 6] = [1, 1, 1, 1, 1, 1];

/// The most elements the parser keeps open inside each other. Every element parser recurses through
/// `parse_inline` or `parse_block`, a few stack frames per level, so a page of thousands of unclosed tags would
/// overflow the stack. Deeper start tags are dropped and their text is kept. The game's pages nest a few levels.
pub const MAX_NESTING: u32 = 128;

/// Process-wide statics, set once on first construction: default text colour black, visited link colour (100,32,164), unvisited link colour blue (0,0,255), and active link colour (192,0,255), all set through the native graphics service. Also the blinking-present flag.
#[derive(Clone, Copy, Default, Debug)]
pub struct StaticColors {
    pub default: u32,
    pub visited: u32,
    pub unvisited: u32,
    pub active: u32,
}

/// One cached bullet buffer: (size, style, colour, buffer).
type BulletEntry = (u32, i32, u32, Option<BufferHandle>);

thread_local! {
    static STATICS: Cell<Option<StaticColors>> = const { Cell::new(None) };
    static BLINKING: Cell<bool> = const { Cell::new(false) };
    /// sBulletBuffers: (size, style, colour, buffer).
    static BULLETS: RefCell<Vec<BulletEntry>> = const { RefCell::new(Vec::new()) };
}

/// The static colours (zero before the first document).
pub fn static_colors() -> StaticColors {
    STATICS.with(std::cell::Cell::get).unwrap_or_default()
}

fn in_set(set: &[i32], t: i32) -> bool {
    set.binary_search(&t).is_ok()
}

impl HTMLDocument {
    /// The parts of construction the parser depends on: on the first call it sets the statics, the default faces, and the default font size table (7 entries).
    pub fn with_env(env: Rc<dyn HtmlEnv>) -> Self {
        STATICS.with(|s| {
            if s.get().is_none() {
                s.set(Some(StaticColors {
                    default: env.rgb_to_native(0, 0, 0),
                    visited: env.rgb_to_native(100, 32, 164),
                    unvisited: env.rgb_to_native(0, 0, 255),
                    active: env.rgb_to_native(192, 0, 255),
                }));
            }
        });
        // Default faces are `arial` and `courier new`.
        let mut d = HTMLDocument {
            env: Some(env),
            variable_face: b"arial".to_vec(),
            fixed_face: b"courier new".to_vec(),
            ..Default::default()
        };
        d.set_font_size_table(&DEFAULT_FONT_SIZES);
        d
    }

    fn env(&self) -> Rc<dyn HtmlEnv> {
        self.env.clone().expect("cHTMLDocument without its environment")
    }

    fn new_id(&mut self) -> u32 {
        self.next_id += 1;
        self.next_id
    }

    fn el(&mut self, mut e: HTMLElement) -> HTMLElement {
        e.id = self.new_id();
        e
    }

    /// Sets the font size table from up to 7 sizes, and the default faces' size becomes entry 3.
    pub fn set_font_size_table(&mut self, t: &[u32]) {
        let n = t.len().min(7);
        self.font_sizes[..n].copy_from_slice(&t[..n]);
        self.variable_font_size = self.font_sizes[3];
        self.fixed_font_size = self.font_sizes[3];
    }

    /// Copies out the font size table.
    pub fn get_font_size_table(&self) -> [u32; 7] {
        self.font_sizes
    }

    /// Returns the face and size of the default variable-width font.
    pub fn get_default_variable_width_font_info(&self) -> (Vec<u8>, u32) {
        (self.variable_face.clone(), self.variable_font_size)
    }

    /// Returns the face and size of the default fixed-width font.
    pub fn get_default_fixed_width_font_info(&self) -> (Vec<u8>, u32) {
        (self.fixed_face.clone(), self.fixed_font_size)
    }

    /// Runs once: stores the base URL, then sets the current font to the default variable-width face, size table entry 3, the default colour, and no style flags.
    pub fn init(&mut self, base_url: &[u8]) -> bool {
        if self.inited {
            return true;
        }
        self.inited = true;
        self.set_base_url(base_url);
        self.font.font_type = 1;
        self.font.size = self.font_sizes[3];
        self.font.color = static_colors().default;
        self.font.flags = 0;
        self.font.pre = false;
        self.font.link_color = false;
        true
    }

    /// Stores the base URL and notifies the window of it.
    pub fn set_base_url(&mut self, url: &[u8]) -> bool {
        self.base_url = Some(url.to_vec());
        self.env().window_base_url(url);
        true
    }

    /// Returns the base URL, if one has been set.
    pub fn get_base_url(&self) -> Option<Vec<u8>> {
        self.base_url.clone()
    }

    /// Returns the body element, if present.
    pub fn body(&self) -> Option<&HTMLElement> {
        self.body.as_ref()
    }

    /// Reports the static flag recording whether blinking text is present.
    pub fn is_blinking_present() -> bool {
        BLINKING.with(std::cell::Cell::get)
    }

    /// Returns the active link colour. The visited link colour getter sits alongside it.
    pub fn get_active_link_color() -> u32 {
        static_colors().active
    }
    pub fn get_visited_link_color() -> u32 {
        static_colors().visited
    }

    /// Reports whether page layout has completed; a companion setter marks that status.
    pub fn is_page_layout_done(&self) -> bool {
        self.layout_done
    }
    pub fn mark_page_layout_status(&mut self, done: bool) {
        self.layout_done = done;
    }

    /// Returns the id of the first named anchor whose name matches `name` exactly (case sensitive).
    pub fn find_anchor(&self, name: &[u8]) -> Option<u32> {
        let body = self.body.as_ref()?;
        for &id in &self.anchors {
            if let Some(e) = body.find(id)
                && let ElementData::Anchor { name: Some(n), .. } = &e.data
                && n.as_slice() == name
            {
                return Some(id);
            }
        }
        None
    }

    /// Saves the current font on the font stack.
    pub fn push_font(&mut self) {
        self.font_stack.push(self.font.clone());
    }

    /// Restores the font from the stack; does nothing if the stack is empty.
    pub fn pop_font(&mut self) {
        if let Some(f) = self.font_stack.pop() {
            self.font = f;
        }
    }

    fn push_style(&mut self, s: i32) {
        self.style_stack.push(self.output_style);
        self.output_style = s;
    }

    fn pop_style(&mut self) {
        if let Some(s) = self.style_stack.pop() {
            self.output_style = s;
        }
    }

    fn attr(&mut self, name: &str) -> Option<Vec<u8>> {
        self.find_attribute(name, true)
    }

    /// Adds a text segment with the current font and output style to the parent container.
    pub fn insert_text_segment(&mut self, text: &[u8], parent: &mut HTMLElement) {
        let env = self.env();
        let fa: FontAttributes = self.font.clone();
        let e = text_segment(&*env, text, &fa, (&self.variable_face, &self.fixed_face), self.output_style);
        let e = self.el(e);
        parent.insert(e);
    }

    /// Entry point: parses the given text into the element tree.
    pub fn parse_sgml_elements(&mut self, text: &[u8]) -> bool {
        self.text = text.to_vec();
        self.pos = 0;
        self.parse_cdata();
        self.get_token(false);
        if self.token == 2 {
            return self.parse_sgml_document_type();
        }
        if self.token == 4 {
            self.parse_html_elements();
            return true;
        }
        self.cdata.clear();
        self.pos = 0;
        self.parse_text_document()
    }

    /// Parses a `<!DOCTYPE HTML ...>` declaration. The attributes are searched for "DTD HTML", reading the version that follows it and the language after "//", then the HTML document is parsed.
    pub fn parse_sgml_document_type(&mut self) -> bool {
        let mut left: Vec<u8> = self.attr_text.iter().take(4).copied().collect();
        make_upper(&mut left);
        if left != b"HTML" {
            return false;
        }
        let keys: Vec<Vec<u8>> = self.attributes.iter().map(|(k, _)| k.clone()).collect();
        for mut k in keys {
            make_upper(&mut k);
            let Some(at) = k.windows(8).position(|w| w == b"DTD HTML") else { continue };
            let mut i = at + 1;
            while i < k.len() && super::shared::html_is_space(&k, i.trunc::<i32>()) {
                i += 1;
            }
            let mut j = i;
            while j < k.len() && (k[j].is_ascii_digit() || k[j] == b'.') {
                j += 1;
            }
            self.doctype_version = k[i.min(k.len())..j.max(i).min(k.len())].to_vec();
            let n = k.len();
            if k[n - 4] == b'/' && k[n - 3] == b'/' {
                self.doctype_language = k[n - 2..].to_vec();
            }
            break;
        }
        self.parse_html_document()
    }

    /// Parses the HTML document content.
    pub fn parse_html_document(&mut self) -> bool {
        self.skip_document_whitespace();
        self.parse_cdata();
        self.get_token(false);
        if self.token != 4 {
            return false;
        }
        self.parse_html_elements();
        true
    }

    /// Parses the HTML element: a new body replaces any previous one (the old one is dropped), then HEAD, BODY, and the closing `</HTML>`.
    pub fn parse_html_elements(&mut self) -> bool {
        let c = static_colors();
        let b = self.el(HTMLElement::body(c.unvisited, c.visited, c.active));
        self.body = Some(b);
        self.skip_document_whitespace();
        if self.token == 4 {
            self.get_token(false);
        }
        self.parse_head();
        self.skip_document_whitespace();
        self.get_token(false);
        self.parse_body();
        self.get_token(true);
        if self.token != 5 {
            self.token_pushed_back = true;
        }
        true
    }

    /// Parses plain text as a single preformatted text segment.
    pub fn parse_text_document(&mut self) -> bool {
        let c = static_colors();
        let mut b = self.el(HTMLElement::body(c.unvisited, c.visited, c.active));
        self.push_font();
        self.font.pre = true;
        let t = self.text.clone();
        self.insert_text_segment(&t, &mut b);
        self.body = Some(b);
        self.pos = self.text.len().trunc::<u32>();
        self.pop_font();
        true
    }

    /// Parses the HEAD element.
    pub fn parse_head(&mut self) -> bool {
        if self.token == 6 {
            self.get_token(true);
        }
        loop {
            match self.token {
                10 => {
                    self.parse_title();
                }
                60 => {
                    self.skip_until_token(61);
                }
                12 => {
                    self.parse_base();
                }
                13 => {
                    self.skip_until_token(14);
                }
                15 => {
                    self.parse_meta();
                }
                16 => {
                    self.parse_link();
                }
                57 => {
                    self.skip_until_token(58);
                }
                17 => {}
                7 => return true,
                _ => {
                    self.token_pushed_back = true;
                    return true;
                }
            }
            self.get_token(true);
        }
    }

    /// Parses the TITLE element.
    pub fn parse_title(&mut self) -> bool {
        self.get_token(false);
        if self.token == 3 {
            self.title = self.cdata.clone();
        }
        self.get_token(true);
        self.token == 11
    }

    /// Parses the BASE element.
    pub fn parse_base(&mut self) -> bool {
        if let Some(h) = self.attr("HREF") {
            self.set_base_url(&h);
        }
        true
    }

    /// Parses META; kept only when it has a CONTENT attribute.
    pub fn parse_meta(&mut self) -> bool {
        let mut m = self.el(HTMLElement::meta());
        let name = self.attr("NAME");
        let content = self.attr("CONTENT");
        let http = self.attr("HTTP-EQUIV");
        let has = content.is_some();
        m.data = ElementData::Meta { name, content, http_equiv: http };
        if !has {
            return false;
        }
        self.metas.push(m);
        true
    }

    /// Parses LINK: when it has an HREF, a link is stored in the document.
    pub fn parse_link(&mut self) -> bool {
        let Some(href) = self.attr("HREF") else { return true };
        let mut l = self.el(HTMLElement::link());
        let abs = self.base_url.clone().map(|b| self.env().full_url(&href, &b));
        let rev = self.attr("REV").is_some();
        let title = self.attr("TITLE");
        l.data = ElementData::Link { title, forward: !rev, href: Some(href), href_absolute: abs };
        self.links.push(l);
        true
    }

    /// Parses the BODY attributes, then BLOCK and INLINE content until the end or a failed element. Tokens belonging to neither set are skipped while the last element parsed.
    pub fn parse_body(&mut self) -> bool {
        let env = self.env();
        let mut bg_url: Vec<u8> = Vec::new();
        if let Some(v) = self.attr("BACKGROUND")
            && let Some(b) = self.base_url.clone()
        {
            bg_url = env.full_url(&v, &b);
        }
        let mut body = self.body.take().expect("ParseBODY without BODY");
        if let Some(v) = self.attr("BGCOLOR") {
            let mut c = 0xff00_0000u32;
            set_color(&v, &mut c);
            if let ElementData::Body { bgcolor, .. } = &mut body.data {
                *bgcolor = Some(c);
            }
        }
        if let Some(v) = self.attr("LINK") {
            let c = native_color(&*env, &v);
            if let ElementData::Body { link, .. } = &mut body.data {
                *link = c;
            }
        }
        if let Some(v) = self.attr("ALINK") {
            let c = native_color(&*env, &v);
            if let ElementData::Body { alink, .. } = &mut body.data {
                *alink = c;
            }
        }
        if let Some(v) = self.attr("VLINK") {
            let c = native_color(&*env, &v);
            if let ElementData::Body { vlink, .. } = &mut body.data {
                *vlink = c;
            }
        }
        if let Some(v) = self.attr("TEXT") {
            self.font.color = native_color(&*env, &v);
            self.font.link_color = false;
        }
        if self.attr("BGPROPERTIES").is_some()
            && let ElementData::Body { fixed_background, .. } = &mut body.data
        {
            *fixed_background = true;
        }
        if !bg_url.is_empty() {
            env.request_image(body.id, &bg_url);
        }
        if self.token == 8 {
            self.get_token(false);
        }
        let mut ok = true;
        loop {
            let t = self.token;
            if in_set(FIRST_BLOCK, t) {
                ok = self.parse_block(&mut body);
            } else if t == 60 {
                ok = self.skip_until_token(61);
            } else if in_set(FIRST_INLINE, t) {
                ok = self.parse_inline(&mut body);
            } else if t == 1 {
                self.token_pushed_back = true;
                self.body = Some(body);
                return true;
            }
            self.get_token(false);
            if !ok {
                break;
            }
        }
        if self.token != 9 {
            self.token_pushed_back = true;
        }
        self.body = Some(body);
        false
    }

    /// Parses flow content into the parent element.
    pub fn parse_flow(&mut self, p: &mut HTMLElement) -> bool {
        let t = self.token;
        if in_set(FIRST_INLINE, t) {
            return self.parse_inline(p);
        }
        if !in_set(FIRST_BLOCK, t) {
            return false;
        }
        self.parse_block(p)
    }

    /// Parses inline content: text, font style, phrase, special and form control elements.
    /// Past [`MAX_NESTING`] open elements an element start tag is dropped (false); text is still added.
    pub fn parse_inline(&mut self, p: &mut HTMLElement) -> bool {
        let t = self.token;
        if t == 3 {
            let c = self.cdata.clone();
            self.insert_text_segment(&c, p);
            return true;
        }
        if self.nesting >= MAX_NESTING {
            return false;
        }
        self.nesting += 1;
        let ok = self.parse_inline_element(p, t);
        self.nesting -= 1;
        ok
    }

    /// The element part of [`Self::parse_inline`] for token `t`.
    fn parse_inline_element(&mut self, p: &mut HTMLElement, t: i32) -> bool {
        if in_set(FIRST_FONTSTYLE, t) {
            return self.parse_fontstyle(p);
        }
        if in_set(FIRST_PHRASE, t) {
            return self.parse_phrase(p);
        }
        if in_set(FIRST_SPECIAL, t) {
            return self.parse_special(p);
        }
        if !in_set(FIRST_FORMCTRL, t) {
            return false;
        }
        self.parse_formctrl(p)
    }

    /// Parses block-level content into the parent element.
    /// Past [`MAX_NESTING`] open elements the start tag is dropped (false).
    pub fn parse_block(&mut self, p: &mut HTMLElement) -> bool {
        if self.nesting >= MAX_NESTING {
            return false;
        }
        self.nesting += 1;
        let ok = self.parse_block_element(p);
        self.nesting -= 1;
        ok
    }

    /// The element part of [`Self::parse_block`] for the current token.
    fn parse_block_element(&mut self, p: &mut HTMLElement) -> bool {
        match self.token {
            101 => {
                self.parse_p(p);
                true
            }
            103 => {
                self.parse_pre(p);
                true
            }
            109 => self.parse_dl(p),
            111 => {
                self.parse_div(p);
                true
            }
            113 => self.skip_until_token(114),
            115 => {
                self.parse_blockquote(p);
                true
            }
            117 => {
                self.parse_form(p);
                true
            }
            119 => {
                self.parse_hr(p);
                true
            }
            120 => self.parse_table(p),
            122 => self.skip_until_token(123),
            124 => self.skip_until_token(125),
            126 => {
                self.parse_div_actual(p, 127, 1);
                true
            }
            128 => self.skip_until_token(129),
            130 => self.skip_until_token(131),
            t => {
                if in_set(FIRST_HEADING, t) {
                    return self.parse_hn(p);
                }
                if !in_set(FIRST_LIST, t) {
                    return false;
                }
                self.parse_list(p)
            }
        }
    }

    /// The loop many containers share: GetToken(0), then INLINE or BLOCK children until a
    /// token of neither. Returns the last token.
    fn inline_or_block_loop(&mut self, e: &mut HTMLElement) -> i32 {
        loop {
            self.get_token(false);
            let t = self.token;
            if in_set(FIRST_INLINE, t) {
                self.parse_inline(e);
                continue;
            }
            if !in_set(FIRST_BLOCK, t) {
                return t;
            }
            self.parse_block(e);
        }
    }

    /// Parses an A (anchor) element into the parent.
    pub fn parse_a(&mut self, p: &mut HTMLElement) -> bool {
        let mut a = self.el(HTMLElement::anchor());
        let href = self.attr("HREF");
        let has_href = href.is_some();
        let mut abs = None;
        if let Some(h) = &href
            && let Some(b) = self.base_url.clone()
        {
            abs = Some(self.env().full_url(h, &b));
        }
        let name = self.attr("NAME");
        if name.is_some() {
            self.anchors.push(a.id);
        }
        a.data = ElementData::Anchor { href, href_absolute: abs.clone(), name };
        self.push_font();
        self.font.link_color = true;
        if has_href {
            let visited = abs.as_ref().is_some_and(|u| self.env().is_visited(u));
            let (v, u) = match self.body.as_ref().map(|b| &b.data) {
                Some(ElementData::Body { link, vlink, .. }) => (*vlink, *link),
                _ => (static_colors().visited, static_colors().unvisited),
            };
            self.font.color = if visited { v } else { u };
            self.font.flags |= 4;
        }
        let t = self.inline_or_block_loop(&mut a);
        let ok = if t == 55 { true } else { self.skip_until_token(55) };
        self.pop_font();
        if !ok {
            return false;
        }
        p.insert(a);
        true
    }

    /// Parses the font style elements: TT, I, B, U, BIG, SMALL, S/STRIKE, and FONT (with SIZE, COLOR, FACE). Their content is then parsed into the parent.
    pub fn parse_fontstyle(&mut self, p: &mut HTMLElement) -> bool {
        self.push_font();
        let t = self.token;
        match t {
            18 => {
                self.font.face_list.clear();
                self.font.font_type = 10;
            }
            20 => self.font.flags |= 2,
            22 => self.font.flags |= 1,
            24 => self.font.flags |= 8,
            26 => self.font.size = self.font_sizes[4],
            28 => self.font.size = self.font_sizes[2],
            30 => self.font.flags |= 4,
            32 => {
                if let Some(v) = self.attr("SIZE") {
                    let i: i64 = if string_left_equals(&v, b'+') {
                        let n = i64::from(convert_to_uint(&v[1..]).cast_signed()) + 3;
                        n.min(6)
                    } else if string_left_equals(&v, b'-') {
                        let n = 3 - i64::from(convert_to_uint(&v[1..]).cast_signed());
                        n.max(0)
                    } else {
                        (i64::from(convert_to_uint(&v).cast_signed())).min(6)
                    };
                    // a negative index reads before the table in the original
                    let i = i.max(0);
                    self.font.size = self.font_sizes[i.wrap::<usize>()];
                }
                if let Some(v) = self.attr("COLOR") {
                    self.font.color = native_color(&*self.env(), &v);
                    self.font.link_color = false;
                }
                if let Some(v) = self.attr("FACE") {
                    self.font.face_list = v;
                    self.font.font_type = 0;
                }
            }
            _ => return false,
        }
        let end = t + 1;
        let mut ok = true;
        let last = loop {
            self.get_token(false);
            let k = self.token;
            if in_set(FIRST_INLINE, k) {
                self.parse_inline(p);
                continue;
            }
            if !in_set(FIRST_BLOCK, k) {
                break k;
            }
            self.parse_block(p);
        };
        if last != end {
            ok = self.skip_until_token(end);
        }
        self.pop_font();
        ok
    }

    /// Parses phrase elements: CODE, SAMP, KBD and VAR use fixed-width; EM, CITE and DFN use italic; STRONG uses bold; ABBR and ACRONYM apply no styling. Their inline content is parsed.
    pub fn parse_phrase(&mut self, p: &mut HTMLElement) -> bool {
        self.push_font();
        let t = self.token;
        let ret = match t {
            40 | 42 | 44 | 46 => {
                self.font.face_list.clear();
                self.font.font_type = 10;
                true
            }
            34 | 38 | 48 => {
                self.font.flags |= 2;
                true
            }
            36 => {
                self.font.flags |= 1;
                true
            }
            50 | 52 => true,
            _ => false,
        };
        self.get_token(false);
        while in_set(FIRST_INLINE, self.token) {
            self.parse_inline(p);
            self.get_token(false);
        }
        if self.token != t + 1 {
            self.skip_until_token(t + 1);
        }
        self.pop_font();
        ret
    }

    /// Parses special inline elements into the parent.
    pub fn parse_special(&mut self, p: &mut HTMLElement) -> bool {
        match self.token {
            54 => self.parse_a(p),
            56 => self.parse_img(p),
            57 => self.skip_until_token(58),
            59 => {
                self.parse_br(p);
                true
            }
            60 => self.skip_until_token(61),
            62 => self.parse_map(p),
            64 => self.skip_until_token(65),
            66 => self.skip_until_token(67),
            68 => self.skip_until_token(69),
            70 => self.parse_span(p),
            72 => self.skip_until_token(73),
            74 => self.parse_blink(p),
            _ => false,
        }
    }

    /// Parses form control elements into the parent.
    pub fn parse_formctrl(&mut self, p: &mut HTMLElement) -> bool {
        match self.token {
            76 => {
                self.parse_input(p);
                true
            }
            77 => self.parse_select(p),
            83 => self.skip_until_token(84),
            85 => self.skip_until_token(86),
            87 => self.skip_until_token(88),
            _ => false,
        }
    }

    pub fn parse_br(&mut self, p: &mut HTMLElement) -> bool {
        let e = self.el(HTMLElement::new(obj::BR));
        p.insert(e);
        true
    }

    /// The attributes are ignored.
    pub fn parse_input(&mut self, p: &mut HTMLElement) -> bool {
        let e = self.el(HTMLElement::new(obj::INPUT));
        p.insert(e);
        true
    }

    pub fn parse_select(&mut self, p: &mut HTMLElement) -> bool {
        let mut s = self.el(HTMLElement::container(obj::SELECT));
        loop {
            self.get_token(true);
            match self.token {
                81 => {
                    self.skip_until_token(82);
                }
                79 => {
                    self.parse_option(&mut s);
                }
                78 => break,
                _ => {
                    if !self.skip_until_token(78) {
                        return false;
                    }
                    break;
                }
            }
        }
        if s.child_count() != 0 {
            p.insert(s);
        }
        true
    }

    /// Content is a single text segment.
    pub fn parse_option(&mut self, p: &mut HTMLElement) -> bool {
        let mut o = self.el(HTMLElement::container(obj::OPTION));
        self.get_token(false);
        let ret = if self.token == 3 {
            let c = self.cdata.clone();
            self.insert_text_segment(&c, &mut o);
            p.insert(o);
            true
        } else {
            false
        };
        if self.token != 80 {
            self.token_pushed_back = true;
        }
        ret
    }

    /// Needs a SRC; reads WIDTH, HEIGHT, ALT and ALIGN. The image is inserted, then `RequestImage` is called with the absolute URL (empty without a base URL).
    pub fn parse_img(&mut self, p: &mut HTMLElement) -> bool {
        let Some(src) = self.attr("SRC") else { return false };
        let mut img = self.el(HTMLElement::img());
        let mut full = Vec::new();
        if let Some(b) = self.base_url.clone() {
            full = self.env().full_url(&src, &b);
        }
        let alt = self.attr("ALT");
        let w = self.attr("WIDTH").map(|v| convert_to_uint(&v));
        let h = self.attr("HEIGHT").map(|v| convert_to_uint(&v));
        let al = self.attr("ALIGN").map(|mut v| make_relative_to_text_alignment_style(&mut v));
        let style = self.output_style;
        if let ElementData::Img { alt: a, width, height, align, output_style, .. } = &mut img.data {
            *a = alt;
            if let Some(w) = w {
                *width = w;
            }
            if let Some(h) = h {
                *height = h;
            }
            if let Some(al) = al {
                *align = al;
            }
            *output_style = style;
        }
        let id = img.id;
        p.insert(img);
        self.env().request_image(id, &full);
        true
    }

    /// Contains AREAs or BLOCKs.
    pub fn parse_map(&mut self, p: &mut HTMLElement) -> bool {
        let mut m = self.el(HTMLElement::container(obj::MAP));
        m.data = ElementData::Map { name: self.attr("NAME") };
        self.get_token(false);

        let ok = if self.token == 155 {
            loop {
                self.parse_area(&mut m);
                self.get_token(false);
                if self.token != 155 {
                    break;
                }
            }
            true
        } else if in_set(FIRST_BLOCK, self.token) {
            let mut r;
            loop {
                r = self.parse_block(&mut m);
                self.get_token(false);
                if !in_set(FIRST_BLOCK, self.token) {
                    break;
                }
            }
            r
        } else {
            false
        };
        if self.token != 63 {
            self.skip_until_token(63);
        }
        if !ok {
            return false;
        }
        p.insert(m);
        true
    }

    /// SHAPE DEFAULT 1, RECT 2, CIRCLE 3, POLY 4.
    pub fn parse_area(&mut self, p: &mut HTMLElement) -> bool {
        let mut a = self.el(HTMLElement::new(obj::AREA));
        let mut shape = 0;
        if let Some(mut v) = self.attr("SHAPE") {
            make_upper(&mut v);
            shape = match v.as_slice() {
                b"DEFAULT" => 1,
                b"RECT" => 2,
                b"CIRCLE" => 3,
                b"POLY" => 4,
                _ => 0,
            };
        }
        a.data = ElementData::Area { shape };
        p.insert(a);
        true
    }

    /// Parses the STYLE attribute `key: value; ...` (colour as raw `#hex` or native `rgb(r,g,b)`, text-decoration, font-family, font-size), then INLINE/BLOCK content.
    /// font-size: the key is searched for "px" and then "pt", but the key is lower-case "font-size", so neither is ever found. Only a size outside 1..255 is reset to 14.
    pub fn parse_span(&mut self, p: &mut HTMLElement) -> bool {
        let mut s = self.el(HTMLElement::container(obj::SPAN));
        self.push_font();
        if let Some(style) = self.attr("STYLE") {
            let find =
                |c: u8, from: usize| style.get(from..).and_then(|r| r.iter().position(|&x| x == c)).map(|i| i + from);
            let mut start = 0usize;
            let mut colon = find(b':', 0);
            while let Some(c) = colon {
                let semi = find(b';', c);
                let mut key = trim_lower(&style[start.min(c)..c]);
                let vend = semi.unwrap_or(style.len()).min(style.len());
                let val = trim_lower(&style[(c + 1).min(vend)..vend]);
                match key.as_slice() {
                    b"color" => {
                        if let Some(v) = scan_hex(&val) {
                            self.font.color = v.trunc::<u32>();
                        } else if let Some((r, g, b)) = scan_rgb(&val) {
                            self.font.color =
                                self.env().rgb_to_native(r.trunc::<u8>(), g.trunc::<u8>(), b.trunc::<u8>());
                        }
                    }
                    b"text-decoration" => match val.as_slice() {
                        b"none" => self.font.flags &= !4,
                        b"underline" => self.font.flags |= 4,
                        b"line-through" => self.font.flags |= 8,
                        _ => {}
                    },
                    b"font-family" => {
                        self.font.face_list = val.clone();
                        self.font.font_type = 0;
                    }
                    b"font-size" => {
                        make_lower(&mut key);
                        for unit in [b"px", b"pt"] {
                            if let Some(i) = key.windows(2).position(|w| w == unit) {
                                let _ = i;
                                self.font.size = atoi(&key).trunc::<u32>();
                                break;
                            }
                        }
                        if self.font.size.wrapping_sub(1) >= 255 {
                            self.font.size = 14;
                        }
                    }
                    _ => {}
                }
                let Some(sc) = semi else { break };
                start = sc + 1;
                if start >= style.len() {
                    break;
                }
                colon = find(b':', start);
            }
        }
        let t = self.inline_or_block_loop(&mut s);
        let ok = if t == 71 { true } else { self.skip_until_token(71) };
        self.pop_font();
        if !ok {
            return false;
        }
        p.insert(s);
        true
    }

    /// Sets the static flag `isBlinkingPresent`.
    pub fn parse_blink(&mut self, p: &mut HTMLElement) -> bool {
        let mut b = self.el(HTMLElement::container(obj::BLINK));
        let t = self.inline_or_block_loop(&mut b);
        BLINKING.with(|x| x.set(true));
        if t != 75 && !self.skip_until_token(75) {
            return false;
        }
        p.insert(b);
        true
    }

    /// Inline content, inserted even when empty.
    pub fn parse_p(&mut self, p: &mut HTMLElement) -> bool {
        let mut e = self.el(HTMLElement::container(obj::P));
        self.get_token(false);
        while in_set(FIRST_INLINE, self.token) {
            self.parse_inline(&mut e);
            self.get_token(false);
        }
        if self.token != 102 {
            self.token_pushed_back = true;
        }
        p.insert(e);
        true
    }

    /// Fixed width (type 2), preformatted; the content goes into the parent.
    pub fn parse_pre(&mut self, p: &mut HTMLElement) -> bool {
        self.push_font();
        self.font.font_type = 2;
        self.font.pre = true;
        self.get_token(false);
        while in_set(FIRST_INLINE, self.token) {
            self.parse_inline(p);
            self.get_token(false);
        }
        if self.token != 104 {
            self.skip_until_token(104);
        }
        self.pop_font();
        true
    }

    pub fn parse_div(&mut self, p: &mut HTMLElement) -> bool {
        let mut s = self.output_style;
        if let Some(mut v) = self.attr("ALIGN") {
            s = make_output_style(&mut v);
        }
        self.parse_div_actual(p, 112, s);
        true
    }

    /// The DIV is inserted first, then FLOW content with the output style.
    pub fn parse_div_actual(&mut self, p: &mut HTMLElement, end: i32, style: i32) -> bool {
        let e = self.el(HTMLElement::container(obj::DIV));
        let mut tmp;
        let d: &mut HTMLElement = if p.is_container() {
            p.children.push(e);
            p.children.last_mut().unwrap()
        } else {
            tmp = e;
            &mut tmp
        };
        self.push_style(style);
        self.get_token(false);
        while in_set(FIRST_FLOW, self.token) {
            self.parse_flow(d);
            self.get_token(false);
        }
        if self.token != end {
            self.skip_until_token(end);
        }
        self.pop_style();
        true
    }

    pub fn parse_blockquote(&mut self, p: &mut HTMLElement) -> bool {
        let mut e = self.el(HTMLElement::container(obj::BLOCKQUOTE));
        self.get_token(false);
        loop {
            if self.token == 60 {
                self.skip_until_token(61);
            } else if in_set(FIRST_BLOCK, self.token) {
                self.parse_block(&mut e);
            } else if in_set(FIRST_INLINE, self.token) {
                self.parse_inline(&mut e);
            } else {
                break;
            }
            self.get_token(false);
        }
        if self.token != 116 {
            self.skip_until_token(116);
        }
        if e.child_count() != 0 {
            p.insert(e);
        }
        true
    }

    pub fn parse_form(&mut self, p: &mut HTMLElement) -> bool {
        let mut e = self.el(HTMLElement::container(obj::FORM));
        loop {
            self.get_token(false);
            let t = self.token;
            let skip = if t == 60 {
                61
            } else if t == 117 {
                118
            } else if in_set(FIRST_INLINE, t) {
                self.parse_inline(&mut e);
                continue;
            } else if in_set(FIRST_BLOCK, t) {
                self.parse_block(&mut e);
                continue;
            } else {
                break;
            };
            self.skip_until_token(skip);
        }
        if self.token != 118 {
            self.skip_until_token(118);
        }
        if e.child_count() != 0 {
            p.insert(e);
        }
        true
    }

    /// Inserted first; reads ALIGN, SIZE and WIDTH (a '%' makes it a percentage and the '%' is removed).
    pub fn parse_hr(&mut self, p: &mut HTMLElement) -> bool {
        let (mut align, mut size, mut width, mut percent) = (3, 1u32, 100u32, 1u32);
        if let Some(mut v) = self.attr("ALIGN") {
            align = make_relative_to_text_alignment_style(&mut v);
        }
        if let Some(v) = self.attr("SIZE") {
            size = convert_to_uint(&v);
        }
        if let Some(mut v) = self.attr("WIDTH") {
            if let Some(i) = v.iter().position(|&c| c == b'%') {
                percent = 1;
                v.truncate(i);
            }
            width = convert_to_uint(&v);
        }
        let mut e = self.el(HTMLElement::new(obj::HR));
        e.data = ElementData::Hr { align, size, width, percent };
        p.insert(e);
        true
    }

    /// H1..H6 with the header font; dropped when empty.
    pub fn parse_hn(&mut self, p: &mut HTMLElement) -> bool {
        let t = self.token;
        let v = t - 89;
        if !(0..=10).contains(&v) {
            return false;
        }
        let i = if v & 1 == 0 { (v / 2).wrap::<usize>() } else { 0 };
        let mut e = self.el(HTMLElement::container(obj::HEADING));
        self.push_font();
        self.font.font_type = HEADER_FONT_TYPE[i];
        self.font.size = HEADER_FONT_SIZE[i];
        self.font.flags = HEADER_FONT_FLAGS[i];
        let last = self.inline_or_block_loop(&mut e);
        if last != t + 1 {
            self.skip_until_token(t + 1);
        }
        self.pop_font();
        if e.child_count() != 0 {
            p.insert(e);
        }
        true
    }

    pub fn parse_list(&mut self, p: &mut HTMLElement) -> bool {
        match self.token {
            105 => self.parse_ul(p),
            107 => self.parse_ol(p),
            _ => false,
        }
    }

    pub fn parse_ul(&mut self, p: &mut HTMLElement) -> bool {
        let n = self.ul_count;
        self.ul_count += 1;
        let mut l = self.el(HTMLElement::list(obj::UL, n));
        let mut ok = true;
        loop {
            self.get_token(false);
            let t = self.token;
            if t == 149 {
                self.parse_li(&mut l, -1);
                ok = true;
            } else if in_set(FIRST_BLOCK, t) {
                ok = self.parse_block(&mut l);
            } else if in_set(FIRST_INLINE, t) {
                ok = self.parse_inline(&mut l);
            } else {
                break;
            }
        }
        if self.token != 106 {
            self.skip_until_token(106);
        }
        if ok && l.child_count() != 0 {
            p.insert(l);
            return true;
        }
        self.ul_count -= 1;
        false
    }

    /// The items are numbered from 1.
    pub fn parse_ol(&mut self, p: &mut HTMLElement) -> bool {
        let n = self.ol_count;
        self.ol_count += 1;
        let mut l = self.el(HTMLElement::list(obj::OL, n));
        let mut num = 1;
        let mut ok = true;
        loop {
            self.get_token(false);
            let t = self.token;
            if t == 149 {
                self.parse_li(&mut l, num);
                num += 1;
                ok = true;
            } else if in_set(FIRST_BLOCK, t) {
                ok = self.parse_block(&mut l);
            } else if in_set(FIRST_INLINE, t) {
                ok = self.parse_inline(&mut l);
            } else {
                break;
            }
        }
        if self.token != 108 {
            self.skip_until_token(108);
        }
        if ok && l.child_count() != 0 {
            p.insert(l);
            return true;
        }
        self.ol_count -= 1;
        false
    }

    /// The item is inserted first, then a bullet (n < 0) or "%3d. ", the hanging indent, and the FLOW content into the item.
    pub fn parse_li(&mut self, list: &mut HTMLElement, n: i32) -> bool {
        let mut li = self.el(HTMLElement::container(obj::LIST_ITEM));
        if n < 0 {
            if let Some(b) = self.create_bullet(0) {
                li.insert(b);
            }
        } else {
            let s = format!("{n:3}. ");
            self.insert_text_segment(s.as_bytes(), &mut li);
        }
        let mut hang = self.el(HTMLElement::container(obj::LIST_ITEM));
        hang.data = ElementData::HangingIndent;
        li.insert(hang);
        list.insert(li);
        let mut tmp;
        let li: &mut HTMLElement = if list.is_container() {
            list.children.last_mut().unwrap()
        } else {
            tmp = HTMLElement::default();
            &mut tmp
        };
        loop {
            self.get_token(false);
            if !in_set(FIRST_FLOW, self.token) {
                break;
            }
            self.parse_flow(li);
        }
        if self.token != 150 {
            self.token_pushed_back = true;
        }
        true
    }

    /// Returns an IMG of the bullet buffer for (size/2, at least 1, style, colour), shared through `sBulletBuffers`. The host draws the buffer using the body background colour or 192,192,192, and the shape.
    pub fn create_bullet(&mut self, style: i32) -> Option<HTMLElement> {
        let size = (self.font.size >> 1).max(1);
        let color = self.font.color;
        let cached = BULLETS
            .with(|b| b.borrow().iter().find(|e| e.1 == style && e.0 == size && e.2 == color).map(|e| e.3.clone()));
        let buf = match cached {
            Some(Some(b)) => b,
            Some(None) => return None,
            None => {
                let bg = match self.body.as_ref().map(|b| &b.data) {
                    Some(ElementData::Body { bgcolor: Some(c), .. }) => {
                        Some(((c >> 16).trunc::<u8>(), (c >> 8).trunc::<u8>(), (*c).trunc::<u8>()))
                    }
                    _ => None,
                };
                let b = self.env().create_bullet_buffer(style, size, color, bg)?;
                BULLETS.with(|v| v.borrow_mut().push((size, style, color, Some(b.clone()))));
                b
            }
        };
        let mut img = self.el(HTMLElement::img());
        if let ElementData::Img { output_style, .. } = &mut img.data {
            *output_style = self.output_style;
        }
        img.img_set_bitmap(Some(buf), (size + 4, size + 2));
        Some(img)
    }

    pub fn parse_dl(&mut self, p: &mut HTMLElement) -> bool {
        let mut e = self.el(HTMLElement::container(obj::DL));
        loop {
            self.get_token(true);
            match self.token {
                151 => {
                    self.parse_dt(&mut e);
                }
                153 => {
                    self.parse_dd(&mut e);
                }
                t if in_set(FIRST_BLOCK, t) => {
                    self.parse_block(&mut e);
                }
                _ => break,
            }
        }
        if self.token != 110 && !self.skip_until_token(110) {
            return false;
        }
        if e.child_count() != 0 {
            p.insert(e);
        }
        true
    }

    fn parse_dt_dd(&mut self, p: &mut HTMLElement, ty: i32, end: i32) -> bool {
        let mut e = self.el(HTMLElement::container(ty));
        self.get_token(false);
        let mut ret = true;
        while in_set(FIRST_INLINE, self.token) {
            let ok = self.parse_inline(&mut e);
            self.get_token(false);
            if !ok {
                ret = false;
                break;
            }
        }
        if self.token != end {
            self.token_pushed_back = true;
        }
        if e.child_count() != 0 {
            p.insert(e);
        }
        ret
    }

    pub fn parse_dt(&mut self, p: &mut HTMLElement) -> bool {
        self.parse_dt_dd(p, obj::DT, 152)
    }

    pub fn parse_dd(&mut self, p: &mut HTMLElement) -> bool {
        self.parse_dt_dd(p, obj::DD, 154)
    }

    /// BORDER, WIDTH, BGCOLOR, CELLPADDING and CELLSPACING are read; CAPTION is skipped; COLGROUP/COL, THEAD, TFOOT and TBODY/TR are handled.
    pub fn parse_table(&mut self, p: &mut HTMLElement) -> bool {
        let env = self.env();
        let mut t = self.el(HTMLElement::table());
        let border = self.attr("BORDER");
        let width = self.attr("WIDTH");
        let bg = self.attr("BGCOLOR");
        let pad = self.attr("CELLPADDING");
        let spc = self.attr("CELLSPACING");
        if let ElementData::Table { border: b, width: w, cellpadding, cellspacing, bgcolor, has_bgcolor, .. } =
            &mut t.data
        {
            if let Some(v) = border {
                set_pixels(&v, b);
            }
            if let Some(v) = width {
                set_length(&v, w);
            }
            if let Some(v) = bg {
                *bgcolor = native_color(&*env, &v); // cHTMLTABLE::SetBGCOLOR
                *has_bgcolor = true;
            }
            if let Some(v) = pad {
                set_length(&v, cellpadding);
            }
            if let Some(v) = spc {
                set_length(&v, cellspacing);
            }
        }
        self.get_token(true);
        if self.token == 132 {
            self.skip_until_token(133);
            self.get_token(true);
        }
        loop {
            match self.token {
                135 => {
                    self.parse_colgroup();
                    self.get_token(true);
                }
                134 => self.get_token(true),
                137 => {
                    self.parse_thead(&mut t);
                    self.get_token(true);
                    break;
                }
                _ => break,
            }
        }
        if self.token == 141 {
            self.parse_tfoot(&mut t);
            self.get_token(true);
        }
        loop {
            match self.token {
                139 | 147 => {
                    self.parse_tbody(&mut t);
                    self.get_token(true);
                }
                121 => {
                    p.insert(t);
                    return true;
                }
                _ => break,
            }
        }
        if !self.skip_until_token(121) {
            return false;
        }
        p.insert(t);
        true
    }

    /// Called on the document itself rather than a table: skips the COLs and pushes back.
    pub fn parse_colgroup(&mut self) -> bool {
        loop {
            self.get_token(true);
            if self.token != 134 {
                break;
            }
        }
        self.token_pushed_back = true;
        true
    }

    fn parse_rows(&mut self, t: &mut HTMLElement, end: i32) -> bool {
        loop {
            self.get_token(true);
            if self.token != 147 {
                break;
            }
            self.parse_tr(t);
        }
        if self.token != end {
            self.token_pushed_back = true;
        }
        true
    }

    pub fn parse_thead(&mut self, t: &mut HTMLElement) -> bool {
        self.parse_rows(t, 138)
    }

    pub fn parse_tfoot(&mut self, t: &mut HTMLElement) -> bool {
        self.parse_rows(t, 142)
    }

    pub fn parse_tbody(&mut self, t: &mut HTMLElement) -> bool {
        if self.token == 139 {
            self.get_token(true);
        }
        while self.token == 147 {
            self.parse_tr(t);
            self.get_token(true);
        }
        if self.token != 140 {
            self.token_pushed_back = true;
        }
        true
    }

    /// Handles the table's background, BGCOLOR (applied to the row) and TH/TD cells. The row is kept, and listed in the table's rows, only when not empty.
    pub fn parse_tr(&mut self, t: &mut HTMLElement) -> bool {
        let mut tr = self.el(HTMLElement::container(obj::TR));
        let (mut bgcolor, mut has_bg) = (0, false);
        if let ElementData::Table { bgcolor: b, has_bgcolor: true, .. } = &t.data {
            bgcolor = *b;
            has_bg = true;
        }
        if let Some(v) = self.attr("BGCOLOR") {
            bgcolor = native_color(&*self.env(), &v);
            has_bg = true;
        }
        tr.data = ElementData::Tr { cells: Vec::new(), bgcolor, has_bgcolor: has_bg };
        self.get_token(true);
        loop {
            match self.token {
                145 => {
                    self.parse_th(&mut tr);
                }
                143 => {
                    self.parse_td(&mut tr);
                }
                148 => break,
                _ => {
                    self.token_pushed_back = true;
                    break;
                }
            }
            self.get_token(true);
        }
        if tr.child_count() == 0 {
            return false;
        }
        let idx = t.children.len();
        let container = t.is_container();
        t.insert(tr);
        if let (true, ElementData::Table { rows, .. }) = (container, &mut t.data) {
            rows.push(idx);
        }
        true
    }

    /// Inserted first (and listed in the row's cells). Reads the row's background, VALIGN, WIDTH, BGCOLOR, NOWRAP and ALIGN; ALIGN gives the output style for the FLOW content.
    pub fn parse_td(&mut self, tr: &mut HTMLElement) -> bool {
        let env = self.env();
        let mut td = self.el(HTMLElement::td());
        if let (
            ElementData::Tr { bgcolor, has_bgcolor: true, .. },
            ElementData::Td { bgcolor: b, has_bgcolor: h, .. },
        ) = (&tr.data, &mut td.data)
        {
            *b = *bgcolor;
            *h = true;
        }
        let valign = self.attr("VALIGN");
        let width = self.attr("WIDTH");
        let bg = self.attr("BGCOLOR");
        let nowrap = self.attr("NOWRAP");
        let align = self.attr("ALIGN");
        if let ElementData::Td { valign: va, width: w, bgcolor, has_bgcolor, nowrap: nw } = &mut td.data {
            if let Some(mut v) = valign {
                make_upper(&mut v);
                match v.as_slice() {
                    b"TOP" => *va = 1,
                    b"MIDDLE" => *va = 2,
                    b"BOTTOM" => *va = 3,
                    b"BASELINE" => *va = 4,
                    _ => {}
                }
            }
            if let Some(v) = width {
                set_length(&v, w);
            }
            if let Some(v) = bg {
                *bgcolor = native_color(&*env, &v); // cHTMLTD::SetBGCOLOR
                *has_bgcolor = true;
            }
            if nowrap.is_some() {
                *nw = true; // cHTMLTD::SetNOWRAP: +0x49 = 1 (the value is upper-cased and unused)
            }
        }
        let style = match align {
            Some(mut v) => make_output_style(&mut v),
            None => 0,
        };
        let idx = tr.children.len();
        let container = tr.is_container();
        tr.insert(td);
        if let (true, ElementData::Tr { cells, .. }) = (container, &mut tr.data) {
            cells.push(idx);
        }
        let mut tmp = HTMLElement::default();
        let td: &mut HTMLElement = if container { tr.children.last_mut().unwrap() } else { &mut tmp };
        self.push_style(style);
        self.get_token(false);
        while in_set(FIRST_FLOW, self.token) {
            self.parse_flow(td);
            self.get_token(false);
        }
        if self.token != 144 {
            self.token_pushed_back = true;
        }
        self.pop_style();
        true
    }

    /// A TH element (type 17), inserted first, with FLOW content.
    pub fn parse_th(&mut self, tr: &mut HTMLElement) -> bool {
        let th = self.el(HTMLElement::container(obj::TH));
        let mut tmp;
        let th: &mut HTMLElement = if tr.is_container() {
            tr.children.push(th);
            tr.children.last_mut().unwrap()
        } else {
            tmp = th;
            &mut tmp
        };
        self.get_token(false);
        while in_set(FIRST_FLOW, self.token) {
            self.parse_flow(th);
            self.get_token(false);
        }
        if self.token != 146 {
            self.token_pushed_back = true;
        }
        true
    }

    /// Re-parses the given text via the SGML element parser (`ParseSGMLElements`).
    pub fn set_document(&mut self, text: &[u8]) -> bool {
        self.parse_sgml_elements(text)
    }

    /// Returns the stored document text.
    pub fn get_document(&self) -> &[u8] {
        &self.text
    }
}

/// LEFT 0, RIGHT 2, CENTER 1, else 0.
// The explicit LEFT arm documents the named value even though it equals the fallback.
#[allow(clippy::match_same_arms)]
pub fn make_output_style(s: &mut Vec<u8>) -> i32 {
    make_upper(s);
    match s.as_slice() {
        b"LEFT" => 0,
        b"RIGHT" => 2,
        b"CENTER" => 1,
        _ => 0,
    }
}

/// LEFT 0, RIGHT 1, TOP 2, MIDDLE 3, BOTTOM and the rest 4.
pub fn make_relative_to_text_alignment_style(s: &mut Vec<u8>) -> i32 {
    make_upper(s);
    match s.as_slice() {
        b"LEFT" => 0,
        b"RIGHT" => 1,
        b"TOP" => 2,
        b"MIDDLE" => 3,
        _ => 4,
    }
}

/// Trims the string, then lower-cases it (used when parsing SPAN styles).
fn trim_lower(s: &[u8]) -> Vec<u8> {
    let a = s.iter().position(|c| !c.is_ascii_whitespace()).unwrap_or(s.len());
    let b = s.iter().rposition(|c| !c.is_ascii_whitespace()).map_or(a, |i| i + 1);
    let mut v = s[a..b.max(a)].to_vec();
    make_lower(&mut v);
    v
}

fn make_lower(s: &mut [u8]) {
    for c in s.iter_mut() {
        if *c < 127 {
            *c = c.to_ascii_lowercase();
        }
    }
}

/// `sscanf(s, "#%lx")`.
fn scan_hex(s: &[u8]) -> Option<u64> {
    let r = s.strip_prefix(b"#")?;
    let r = trim_start(r);
    let r = if r.len() >= 2 && r[0] == b'0' && (r[1] | 0x20) == b'x' { &r[2..] } else { r };
    let n = r.iter().take_while(|c| c.is_ascii_hexdigit()).count();
    if n == 0 {
        return None;
    }
    let mut v = 0u64;
    for &c in &r[..n] {
        v = v.wrapping_mul(16).wrapping_add(u64::from((c as char).to_digit(16).unwrap()));
    }
    Some(v)
}

fn trim_start(s: &[u8]) -> &[u8] {
    let a = s.iter().position(|c| !c.is_ascii_whitespace()).unwrap_or(s.len());
    &s[a..]
}

/// `sscanf(s, "rgb(%ld,%ld,%ld)")` with the three conversions done.
fn scan_rgb(s: &[u8]) -> Option<(i64, i64, i64)> {
    let mut r = s.strip_prefix(b"rgb(")?;
    let mut out = [0i64; 3];
    for (i, o) in out.iter_mut().enumerate() {
        r = trim_start(r);
        let neg = r.first() == Some(&b'-');
        if matches!(r.first(), Some(b'-' | b'+')) {
            r = &r[1..];
        }
        let n = r.iter().take_while(|c| c.is_ascii_digit()).count();
        if n == 0 {
            return None;
        }
        let v = atoi(&r[..n]);
        *o = if neg { -v } else { v };
        r = &r[n..];
        if i < 2 {
            r = r.strip_prefix(b",")?;
        }
    }
    Some((out[0], out[1], out[2]))
}

fn atoi(s: &[u8]) -> i64 {
    let s = trim_start(s);
    let (neg, s) = match s.first() {
        Some(b'-') => (true, &s[1..]),
        Some(b'+') => (false, &s[1..]),
        _ => (false, s),
    };
    let mut v = 0i64;
    for &c in s.iter().take_while(|c| c.is_ascii_digit()) {
        v = v.wrapping_mul(10).wrapping_add(i64::from(c - b'0'));
    }
    if neg { -v } else { v }
}
