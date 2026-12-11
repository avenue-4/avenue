//! The HTML document model on small hand-written pages: the tokenizer (tags, attributes, comments, CDATA), the
//! recursive-descent parser (head, body, inline styles, links, images, lists, tables, forms, maps, spans) and the
//! element helpers (entity decoding, whitespace folding, font choice). Every page is parsed through a recording
//! [`HtmlEnv`], so each test checks both the element tree and what the parser asked of the framework.
//! Malformed, empty, huge and deeply nested pages must parse without a panic.

use std::cell::RefCell;
use std::rc::Rc;

use av_win::html_doc::HTMLDocument;
use av_win::html_doc::document::{get_string_for_escape, lookup_tag, make_upper, split_tag, strip_white_space, token};
use av_win::html_doc::elements::{
    BufferHandle, ElementData, FontAttributes, FontHandle, HTMLElement, HtmlEnv, HtmlFont, PickResult, TextSegment,
    decode_entities, fix_text_segment_whitespace, get_font, obj,
};
use av_win::html_doc::parser::{
    DEFAULT_FONT_SIZES, HEADER_FONT_SIZE, make_output_style, make_relative_to_text_alignment_style, static_colors,
};
use av_win::html_doc::shared::Length;
use av_win::testing::MemBuffer;
use framework::math::Rect;

/// The base URL every parsed page starts with.
const BASE: &str = "sc4://html/help/index.htm";

/// The native colour the recording environment hands out: a marker byte over the packed RGB value, so a test can
/// tell a converted colour from a raw one.
fn native(r: u8, g: u8, b: u8) -> u32 {
    0xAA00_0000 | u32::from(r) << 16 | u32::from(g) << 8 | u32::from(b)
}

/// A font that only records the style calls the text segment makes on it.
#[derive(Default)]
struct Font {
    styles: RefCell<Vec<(u32, bool)>>,
}

impl HtmlFont for Font {
    fn set_style(&self, style: u32, on: bool) {
        self.styles.borrow_mut().push((style, on));
    }
    fn line_height(&self) -> i32 {
        12
    }
    fn char_height(&self) -> i32 {
        10
    }
    fn above_baseline(&self) -> i32 {
        9
    }
    fn words_to_fit(&self, text: &[u8], _width: u32) -> u32 {
        u32::try_from(text.len()).unwrap()
    }
    fn chars_to_fit(&self, text: &[u8], _width: u32, out: &mut u32) -> u32 {
        *out = u32::try_from(text.len()).unwrap();
        *out
    }
    fn string_width(&self, text: &[u8]) -> i32 {
        i32::try_from(text.len()).unwrap() * 6
    }
    fn draw_text_line(
        &self,
        _: &Rc<dyn av_win::draw::BufferInterface>,
        _: i32,
        _: i32,
        _: &[u8],
        _: u32,
        _: u32,
        _: Option<&Rect>,
    ) {
    }
}

/// The framework services the parser reaches, recorded.
#[derive(Default)]
struct Env {
    /// `font_acquire` calls: (names, type, size, style).
    fonts: RefCell<Vec<(String, u32, u32, u32)>>,
    /// The face names `font_acquire` answers with a font; every other request gets none.
    known_faces: Vec<&'static str>,
    /// The fonts handed out, in order.
    handed: RefCell<Vec<Rc<Font>>>,
    /// `request_image` calls: (element id, full URL).
    requests: RefCell<Vec<(u32, String)>>,
    /// `window_base_url` calls.
    bases: RefCell<Vec<String>>,
    /// The full URLs `is_visited` answers true for.
    visited: Vec<&'static str>,
    /// `create_bullet_buffer` calls: (style, size, colour, background).
    bullets: RefCell<Vec<(i32, u32, u32, Option<(u8, u8, u8)>)>>,
}

impl HtmlEnv for Env {
    fn rgb_to_native(&self, r: u8, g: u8, b: u8) -> u32 {
        native(r, g, b)
    }
    fn font_acquire(&self, names: &[u8], font_type: u32, size: u32, style: u32, share: bool) -> Option<FontHandle> {
        assert!(share, "the document always asks for shared fonts");
        let n = String::from_utf8_lossy(names).into_owned();
        self.fonts.borrow_mut().push((n.clone(), font_type, size, style));
        if !self.known_faces.contains(&n.as_str()) {
            return None;
        }
        let f = Rc::new(Font::default());
        self.handed.borrow_mut().push(f.clone());
        Some(f)
    }
    fn full_url(&self, href: &[u8], base: &[u8]) -> Vec<u8> {
        [base, b"|", href].concat()
    }
    fn is_visited(&self, url: &[u8]) -> bool {
        self.visited.iter().any(|v| v.as_bytes() == url)
    }
    fn window_base_url(&self, url: &[u8]) {
        self.bases.borrow_mut().push(String::from_utf8_lossy(url).into_owned());
    }
    fn request_image(&self, id: u32, url: &[u8]) {
        self.requests.borrow_mut().push((id, String::from_utf8_lossy(url).into_owned()));
    }
    fn create_bullet_buffer(
        &self,
        style: i32,
        size: u32,
        color: u32,
        bg: Option<(u8, u8, u8)>,
    ) -> Option<BufferHandle> {
        self.bullets.borrow_mut().push((style, size, color, bg));
        Some(MemBuffer::new(size + 4, size + 2))
    }
}

impl Env {
    fn fonts(&self) -> Vec<(String, u32, u32, u32)> {
        std::mem::take(&mut *self.fonts.borrow_mut())
    }
}

/// A document over `env`, initialised with [`BASE`], after parsing `html`. Returns the parse result too.
fn parse_with(env: Env, html: &str) -> (HTMLDocument, Rc<Env>, bool) {
    let env = Rc::new(env);
    let mut d = HTMLDocument::with_env(env.clone());
    assert!(d.init(BASE.as_bytes()));
    let ok = d.parse_sgml_elements(html.as_bytes());
    (d, env, ok)
}

/// [`parse_with`] on a default environment; the parse must succeed.
fn parse(html: &str) -> (HTMLDocument, Rc<Env>) {
    let (d, env, ok) = parse_with(Env::default(), html);
    assert!(ok, "parse failed: {html}");
    (d, env)
}

/// `<html><body>` + `inner` + `</body></html>`.
fn page(inner: &str) -> String {
    format!("<html><body>{inner}</body></html>")
}

fn type_name(t: i32) -> &'static str {
    match t {
        obj::BODY => "BODY",
        obj::TEXT => "TEXT",
        obj::HEADING => "H",
        obj::IMG => "IMG",
        obj::ANCHOR => "A",
        obj::HR => "HR",
        obj::UL => "UL",
        obj::OL => "OL",
        obj::DL => "DL",
        obj::DT => "DT",
        obj::DD => "DD",
        obj::LINK => "LINK",
        obj::LIST_ITEM => "LI",
        obj::TABLE => "TABLE",
        obj::TR => "TR",
        obj::TD => "TD",
        obj::TH => "TH",
        obj::DIV => "DIV",
        obj::BLOCKQUOTE => "BLOCKQUOTE",
        obj::P => "P",
        obj::BR => "BR",
        obj::MAP => "MAP",
        obj::AREA => "AREA",
        obj::FORM => "FORM",
        obj::INPUT => "INPUT",
        obj::SELECT => "SELECT",
        obj::OPTION => "OPTION",
        obj::META => "META",
        obj::BLINK => "BLINK",
        obj::SPAN => "SPAN",
        _ => "?",
    }
}

/// A compact picture of an element: text segments quoted, the hanging indent as `HANG`, containers with their
/// children in brackets.
fn dump(e: &HTMLElement) -> String {
    match &e.data {
        ElementData::Text(t) => return format!("{:?}", String::from_utf8_lossy(&t.text)),
        ElementData::HangingIndent => return "HANG".into(),
        _ => {}
    }
    let mut s = type_name(e.obj_type).to_string();
    if !e.children.is_empty() {
        s.push('[');
        s.push_str(&e.children.iter().map(dump).collect::<Vec<_>>().join(" "));
        s.push(']');
    }
    s
}

/// The body's children, dumped.
fn tree(d: &HTMLDocument) -> String {
    let body = d.body.as_ref().expect("a body");
    assert_eq!(body.obj_type, obj::BODY);
    body.children.iter().map(dump).collect::<Vec<_>>().join(" ")
}

/// The text segments of the body, depth first.
fn segments(d: &HTMLDocument) -> Vec<TextSegment> {
    let mut out = Vec::new();
    d.body.as_ref().unwrap().walk(&mut |e| {
        if let ElementData::Text(t) = &e.data {
            out.push(t.clone());
        }
    });
    out
}

/// The elements of type `t` in the body, depth first.
fn all_of(d: &HTMLDocument, t: i32) -> Vec<HTMLElement> {
    let mut out = Vec::new();
    d.body.as_ref().unwrap().walk(&mut |e| {
        if e.obj_type == t && !matches!(e.data, ElementData::HangingIndent) {
            out.push(e.clone());
        }
    });
    out
}

fn arial(size: u32, style: u32) -> (String, u32, u32, u32) {
    ("arial".into(), 0, size, style)
}

// ---------------------------------------------------------------------------
// Tokenizer helpers
// ---------------------------------------------------------------------------

/// Leading and trailing HTML whitespace (tab, LF, FF, CR, space) is removed; inner whitespace and other bytes stay.
#[test]
fn strip_white_space_trims_both_ends_only() {
    let strip = |s: &[u8]| {
        let mut v = s.to_vec();
        strip_white_space(&mut v);
        v
    };
    assert_eq!(strip(b"  a  b \t\r\n"), b"a  b");
    assert_eq!(strip(b"\x0cx\x0c"), b"x");
    assert_eq!(strip(b""), b"");
    assert_eq!(strip(b" \t \n "), b"");
    // A vertical tab is not HTML whitespace.
    assert_eq!(strip(b"\x0bx\x0b"), b"\x0bx\x0b");
}

/// A tag splits at its first whitespace: the name is upper-cased, the rest becomes the attribute text. A tag that
/// starts with whitespace has an empty name, so `< b>` is an unknown tag.
#[test]
fn split_tag_separates_name_and_attributes() {
    let split = |s: &str| {
        let mut t = s.as_bytes().to_vec();
        let mut a = b"stale".to_vec();
        split_tag(&mut t, &mut a);
        (String::from_utf8(t).unwrap(), String::from_utf8(a).unwrap())
    };
    assert_eq!(split("a href=x"), ("A".into(), "href=x".into()));
    assert_eq!(split("table"), ("TABLE".into(), String::new()));
    assert_eq!(split("td \t nowrap  align=left "), ("TD".into(), "nowrap  align=left".into()));
    assert_eq!(split(" b"), (String::new(), "b".into()));
    assert_eq!(split("/Font"), ("/FONT".into(), String::new()));
}

/// The tag table is case sensitive (the tokenizer upper-cases first), stops at a NUL and knows the end tags.
#[test]
fn tag_lookup_matches_the_table() {
    assert_eq!(lookup_tag(b"TABLE"), Some(120));
    assert_eq!(lookup_tag(b"/TABLE"), Some(121));
    assert_eq!(lookup_tag(b"!DOCTYPE"), Some(token::DOCTYPE));
    assert_eq!(lookup_tag(b"HTML"), Some(4));
    assert_eq!(lookup_tag(b"B\0junk"), Some(22));
    assert_eq!(lookup_tag(b"table"), None);
    assert_eq!(lookup_tag(b"MARQUEE"), None);
    assert_eq!(lookup_tag(b""), None);
}

/// Named entities map to their Latin-1 character in UTF-8; unknown names (also the empty one) give `?`.
#[test]
fn named_entities_resolve_to_latin1_in_utf8() {
    assert_eq!(get_string_for_escape(b"amp"), b"&");
    assert_eq!(get_string_for_escape(b"lt"), b"<");
    assert_eq!(get_string_for_escape(b"quot"), b"\"");
    assert_eq!(get_string_for_escape(b"eacute"), "é".as_bytes());
    assert_eq!(get_string_for_escape(b"Eacute"), "É".as_bytes());
    assert_eq!(get_string_for_escape(b"yuml"), "ÿ".as_bytes());
    assert_eq!(get_string_for_escape(b"AMP"), b"?", "entity names are case sensitive");
    assert_eq!(get_string_for_escape(b"euro"), b"?");
    assert_eq!(get_string_for_escape(b""), b"?");
}

/// Upper-casing only touches ASCII letters, so UTF-8 sequences survive unchanged.
#[test]
fn make_upper_leaves_non_ascii_bytes_alone() {
    let mut s = "aBc-é/z".as_bytes().to_vec();
    make_upper(&mut s);
    assert_eq!(s, "ABC-é/Z".as_bytes());
}

/// `get_token(false)` returns the text before a tag as CDATA, then the tag, then EOF; `get_token(true)` drops
/// the text and returns the tag directly.
#[test]
fn get_token_reads_text_then_tags_then_eof() {
    let mut d = HTMLDocument::default();
    d.text = b"hello <B class=x>world".to_vec();
    d.get_token(false);
    assert_eq!((d.token, d.cdata.as_slice()), (token::CDATA, &b"hello "[..]));
    d.get_token(false);
    assert_eq!((d.token, d.tag.as_slice()), (22, &b"B"[..]));
    assert_eq!(d.attributes, vec![(b"CLASS".to_vec(), b"x".to_vec())]);
    assert!(d.attr_text.is_empty(), "the attribute text is consumed");
    d.get_token(false);
    assert_eq!((d.token, d.cdata.as_slice()), (token::CDATA, &b"world"[..]));
    d.get_token(false);
    assert_eq!(d.token, token::EOF);
    d.get_token(false);
    assert_eq!(d.token, token::EOF, "EOF repeats");

    let mut d = HTMLDocument::default();
    d.text = b"dropped text<I>".to_vec();
    d.get_token(true);
    assert_eq!(d.token, 20);
}

/// A pushed-back token is returned again; a pushed-back CDATA is skipped when a tag is wanted.
#[test]
fn pushed_back_tokens_are_returned_again() {
    let mut d = HTMLDocument::default();
    d.text = b"<P>text<BR>".to_vec();
    d.get_token(false);
    assert_eq!(d.token, 101);
    d.token_pushed_back = true;
    d.get_token(true);
    assert_eq!(d.token, 101);
    assert!(!d.token_pushed_back);
    d.get_token(false);
    assert_eq!(d.token, token::CDATA);
    d.token_pushed_back = true;
    d.get_token(true);
    assert_eq!(d.token, 59, "the pushed-back text is passed over for the next tag");
}

/// A `<` without a closing `>` gives token 0 and moves just past the `<`; unknown tags give token 0 as well.
#[test]
fn unterminated_and_unknown_tags_give_token_zero() {
    let mut d = HTMLDocument::default();
    d.text = b"<b".to_vec();
    d.get_token(true);
    assert_eq!((d.token, d.pos), (token::NONE, 1));
    d.get_token(false);
    assert_eq!((d.token, d.cdata.as_slice()), (token::CDATA, &b"b"[..]));
    d.get_token(false);
    assert_eq!(d.token, token::EOF);

    let mut d = HTMLDocument::default();
    d.text = b"<marquee speed=3>".to_vec();
    d.get_token(true);
    assert_eq!(d.token, token::NONE);
    assert_eq!(d.tag, b"MARQUEE");
    assert_eq!(d.attributes, vec![(b"SPEED".to_vec(), b"3".to_vec())]);
}

/// Comments are skipped wherever they are; an unterminated comment runs to the end of the text.
#[test]
fn comments_are_skipped_by_the_tokenizer() {
    let mut d = HTMLDocument::default();
    d.text = b"a<!-- <b>not a tag</b> -->b<!---->c<!-- open".to_vec();
    d.get_token(false);
    assert_eq!((d.token, d.cdata.as_slice()), (token::CDATA, &b"abc"[..]));
    assert_eq!(d.pos as usize, d.text.len());
    d.get_token(false);
    assert_eq!(d.token, token::EOF);
    // A comment opener at the very end.
    let mut d = HTMLDocument::default();
    d.text = b"x<!--".to_vec();
    d.get_token(false);
    assert_eq!((d.token, d.cdata.as_slice()), (token::CDATA, &b"x"[..]));
    d.get_token(false);
    assert_eq!(d.token, token::EOF);
}

/// Attribute names are upper-cased and the first of two equal names wins; values may be double-quoted,
/// single-quoted, unquoted or absent; an unterminated quote runs to the end of the tag.
#[test]
fn attribute_list_forms() {
    let mut d = HTMLDocument::default();
    d.text = br#"<a HREF="x y" name='n' checked id=5 href="dup" title="open>"#.to_vec();
    d.get_token(true);
    let attrs: Vec<(String, String)> = d
        .attributes
        .iter()
        .map(|(k, v)| (String::from_utf8_lossy(k).into_owned(), String::from_utf8_lossy(v).into_owned()))
        .collect();
    let want: Vec<(String, String)> = [("HREF", "x y"), ("NAME", "n"), ("CHECKED", ""), ("ID", "5"), ("TITLE", "open")]
        .iter()
        .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
        .collect();
    assert_eq!(attrs, want);
    // Looking up without erasing keeps the attribute, erasing removes it.
    assert_eq!(d.find_attribute("ID", false), Some(b"5".to_vec()));
    assert_eq!(d.find_attribute("ID", true), Some(b"5".to_vec()));
    assert_eq!(d.find_attribute("ID", true), None);
    assert_eq!(d.find_attribute("id", false), None, "lookups use the upper-case name");
}

/// Odd attribute text (stray `=`, quotes, lone names, non-ASCII bytes) never panics and never yields an empty name.
#[test]
fn malformed_attribute_lists_do_not_panic() {
    for attrs in [
        "=",
        "==",
        "=x",
        "a=",
        "a= ",
        "a=\"",
        "a='",
        "\"q\"",
        "\"",
        "a=\"\" b=\"2\"",
        "a ' b",
        "é=1 ü",
        "a=1=2=3",
        "----",
        "/ / /",
        "a\t=\tb",
    ] {
        let mut d = HTMLDocument::default();
        d.text = format!("<td {attrs}>").into_bytes();
        d.get_token(true);
        assert_eq!(d.token, 143, "{attrs:?}");
        assert!(d.attributes.iter().all(|(k, _)| !k.is_empty()), "{attrs:?}: {:?}", d.attributes);
    }
}

/// Skipping to a token stops on it, or reports false at the end; whitespace skipping stops at the first other byte.
#[test]
fn skip_helpers_stop_where_expected() {
    let mut d = HTMLDocument::default();
    d.text = b"a<b>c</b><i>".to_vec();
    assert!(d.skip_until_token(23));
    assert_eq!(d.token, 23);
    assert!(!d.skip_until_token(121));
    let mut d = HTMLDocument::default();
    d.text = b" \r\n\t x".to_vec();
    d.skip_document_whitespace();
    assert_eq!(d.pos, 5);
    d.skip_document_whitespace();
    assert_eq!(d.pos, 5);
}

// ---------------------------------------------------------------------------
// Element helpers
// ---------------------------------------------------------------------------

/// Named and numeric entities (decimal, `#x` and `#X` hex) are decoded; unknown names become `?`; numeric values
/// keep their low byte as a Latin-1 character; a `&` without a later `;` stops decoding.
#[test]
fn entity_decoding() {
    let dec = |s: &str| String::from_utf8(decode_entities(s.as_bytes())).unwrap();
    assert_eq!(dec("A &amp; B &lt;tag&gt;"), "A & B <tag>");
    assert_eq!(dec("&#65;&#x42;&#X43;&#321;"), "ABCA");
    assert_eq!(dec("&copy; &nbsp;|"), "© \u{a0}|");
    assert_eq!(dec("&bogus; &;"), "? ?");
    assert_eq!(dec("tail &amp no semicolon"), "tail &amp no semicolon");
    assert_eq!(dec("a;b&c"), "a;b&c");
    assert_eq!(dec("&amp;&amp;&"), "&&&");
    assert_eq!(dec(""), "");
}

/// Outside preformatted text every whitespace run folds to one space; preformatted text keeps spaces and turns
/// CRLF, CR and LF into LF.
#[test]
fn whitespace_folding() {
    let fix = |s: &[u8], pre: bool| {
        let mut v = s.to_vec();
        fix_text_segment_whitespace(&mut v, pre);
        v
    };
    assert_eq!(fix(b"  a \t\n b  ", false), b" a b ");
    assert_eq!(fix("é  ü".as_bytes(), false), "é ü".as_bytes());
    assert_eq!(fix(b"", false), b"");
    assert_eq!(fix(b"a\r\nb\rc\nd  e\r", true), b"a\nb\nc\nd  e\n");
    assert_eq!(fix(b"\r\r\n\n", true), b"\n\n\n");
}

/// A face list is tried name by name (style passed through); when none is found the font type's bits pick the
/// default variable face (bit 1), the fixed face (bit 2) or the type itself with no name.
#[test]
fn font_choice_tries_faces_then_the_type() {
    let env = Env { known_faces: vec!["Helvetica"], ..Default::default() };
    let faces: (&[u8], &[u8]) = (b"arial", b"courier new");
    let fa = |list: &str, t: i32| FontAttributes {
        face_list: list.as_bytes().to_vec(),
        font_type: t,
        size: 12,
        flags: 3,
        ..Default::default()
    };
    assert!(get_font(&env, &fa("Verdana,Helvetica,Arial", 1), faces).is_some());
    assert_eq!(
        env.fonts().iter().map(|f| f.0.clone()).collect::<Vec<_>>(),
        ["Verdana", "Helvetica"],
        "stops at the first face found"
    );
    assert!(get_font(&env, &fa("Nope,,", 1), faces).is_none());
    assert_eq!(
        env.fonts(),
        [("Nope".into(), 0, 12, 3), (String::new(), 0, 12, 3), (String::new(), 0, 12, 3), arial(12, 3)]
    );
    get_font(&env, &fa("", 2), faces);
    assert_eq!(env.fonts(), [("courier new".into(), 0, 12, 3)]);
    get_font(&env, &fa("", 10), faces);
    assert_eq!(env.fonts(), [("courier new".into(), 0, 12, 3)], "type 10 (TT, CODE) has bit 2 set");
    get_font(&env, &fa("", 9), faces);
    assert_eq!(env.fonts(), [arial(12, 3)], "type 9 (headings) has bit 1 set");
    get_font(&env, &fa("", 8), faces);
    assert_eq!(env.fonts(), [(String::new(), 8, 12, 3)]);
}

/// Alignment keywords: LEFT/CENTER/RIGHT for the output style, LEFT/RIGHT/TOP/MIDDLE/BOTTOM for images and rules.
#[test]
fn alignment_keywords() {
    let out = |s: &str| make_output_style(&mut s.as_bytes().to_vec());
    let rel = |s: &str| make_relative_to_text_alignment_style(&mut s.as_bytes().to_vec());
    assert_eq!([out("left"), out("Center"), out("RIGHT"), out("justify"), out("")], [0, 1, 2, 0, 0]);
    assert_eq!(
        [rel("left"), rel("right"), rel("top"), rel("middle"), rel("bottom"), rel("baseline")],
        [0, 1, 2, 3, 4, 4]
    );
}

/// Draw rects grow as a union; empty rects are ignored; hit-testing finds the selectable anchor around a text
/// segment only inside the segment's laid-out line rectangles.
#[test]
fn element_rects_and_picking() {
    let e = HTMLElement::container(obj::P);
    e.add_draw_rect(&Rect::new(5, 5, 5, 20));
    assert!(!e.has_draw_rect.get(), "an empty rect is ignored");
    e.add_draw_rect(&Rect::new(10, 10, 20, 20));
    e.add_draw_rect(&Rect::new(0, 15, 15, 30));
    assert_eq!(e.draw_rect.get(), Rect::new(0, 10, 20, 30));

    let (d, _) = parse(&page("<a href=x.htm>link</a>"));
    let mut body = d.body.clone().unwrap();
    let a_id = body.children[0].id;
    body.draw_rect.set(Rect::new(0, 0, 100, 100));
    let a = &mut body.children[0];
    a.draw_rect.set(Rect::new(0, 0, 50, 20));
    let t = &a.children[0];
    t.draw_rect.set(Rect::new(0, 0, 50, 20));
    if let ElementData::Text(seg) = &t.data {
        seg.rects.borrow_mut().push(av_win::html_doc::elements::RenderArea {
            rect: Rect::new(0, 0, 30, 10),
            start: 0,
            len: 4,
        });
    }
    assert_eq!(body.pick(5, 5), PickResult::Hit(a_id));
    assert_eq!(body.pick(40, 5), PickResult::Miss, "outside the line rectangles");
    assert_eq!(body.pick(60, 60), PickResult::Miss);
    assert_eq!(body.pick(200, 5), PickResult::Miss);
    assert!(body.children[0].selectable());
    assert!(!body.selectable());
}

// ---------------------------------------------------------------------------
// Document state
// ---------------------------------------------------------------------------

/// A new document has the default faces and the 7-entry size table, whose entry 3 is the default size; a shorter
/// table only replaces its first entries.
#[test]
fn font_size_table_and_default_faces() {
    let env: Rc<dyn HtmlEnv> = Rc::new(Env::default());
    let mut d = HTMLDocument::with_env(env);
    assert_eq!(d.get_font_size_table(), DEFAULT_FONT_SIZES);
    assert_eq!(d.get_default_variable_width_font_info(), (b"arial".to_vec(), 14));
    assert_eq!(d.get_default_fixed_width_font_info(), (b"courier new".to_vec(), 14));
    d.set_font_size_table(&[1, 2, 3, 4, 5, 6, 7, 8, 9]);
    assert_eq!(d.get_font_size_table(), [1, 2, 3, 4, 5, 6, 7]);
    assert_eq!(d.get_default_variable_width_font_info().1, 4);
    d.set_font_size_table(&[20, 21]);
    assert_eq!(d.get_font_size_table(), [20, 21, 3, 4, 5, 6, 7]);
    d.set_font_size_table(&[]);
    assert_eq!(d.get_font_size_table(), [20, 21, 3, 4, 5, 6, 7]);
}

/// `init` runs once: it stores the base URL (telling the window) and sets the default font; a second call changes
/// nothing. The layout flag and the font stack are plain state.
#[test]
fn init_base_url_and_font_stack() {
    let env = Rc::new(Env::default());
    let mut d = HTMLDocument::with_env(env.clone());
    assert_eq!(d.get_base_url(), None);
    assert!(d.init(b"sc4://a/b.htm"));
    assert!(d.init(b"sc4://other"));
    assert_eq!(d.get_base_url(), Some(b"sc4://a/b.htm".to_vec()));
    assert_eq!(*env.bases.borrow(), ["sc4://a/b.htm"]);
    assert_eq!((d.font.font_type, d.font.size, d.font.flags, d.font.pre), (1, 14, 0, false));
    assert_eq!(d.font.color, static_colors().default);

    d.pop_font();
    assert_eq!(d.font.size, 14, "popping an empty stack does nothing");
    d.push_font();
    d.font.size = 99;
    d.font.flags = 7;
    d.pop_font();
    assert_eq!((d.font.size, d.font.flags), (14, 0));

    assert!(!d.is_page_layout_done());
    d.mark_page_layout_status(true);
    assert!(d.is_page_layout_done());
    assert_eq!(HTMLDocument::get_active_link_color(), static_colors().active);
    assert_eq!(HTMLDocument::get_visited_link_color(), static_colors().visited);
}

// ---------------------------------------------------------------------------
// Document structure
// ---------------------------------------------------------------------------

/// Without an `<HTML>` tag (also an empty text) the whole text is one preformatted segment, tags included;
/// entities are still decoded and line ends normalised.
#[test]
fn text_without_html_tag_is_one_preformatted_segment() {
    let (d, env) = parse("line one\r\nline  two <b>x</b> &amp;");
    assert_eq!(tree(&d), "\"line one\\nline  two <b>x</b> &\"");
    let s = &segments(&d)[0];
    assert!(s.pre && !s.link_color);
    assert_eq!(env.fonts(), [arial(14, 0)]);
    let (d, _) = parse("");
    assert_eq!(tree(&d), "\"\"");
    let (d, _) = parse("<body>not html</body>");
    assert_eq!(tree(&d), "\"<body>not html</body>\"");
}

/// Text before the `<HTML>` tag is dropped; the whitespace right after `<BODY>` is skipped; whitespace runs fold;
/// `</BODY>` and `</HTML>` are passed over.
#[test]
fn minimal_page_with_inline_bold() {
    let (d, env) = parse("junk <html>\n <body>\n Hello   <b>bold</b> world\n</body></html>");
    assert_eq!(tree(&d), r#""Hello " "bold" " world ""#);
    assert_eq!(env.fonts(), [arial(14, 0), arial(14, 1), arial(14, 0)]);
    assert_eq!(d.get_document(), b"junk <html>\n <body>\n Hello   <b>bold</b> world\n</body></html>");
}

/// The head: TITLE, METAs with a CONTENT (others dropped), LINKs with an HREF (made absolute against the base URL
/// at that point), BASE (stored, the window told), STYLE and SCRIPT skipped.
#[test]
fn head_elements() {
    let (d, env) = parse(concat!(
        "<html><head><title>My Page</title>",
        "<meta name=\"author\" content=\"Me\"><meta name=\"nothing\">",
        "<meta http-equiv=refresh content=5>",
        "<link rel=next href=\"two.htm\" title=\"Two\"><link rev=made href=\"me.htm\"><link title=none>",
        "<base href=\"sc4://other/base.htm\">",
        "<style>p { color: red }</style><script>var x = 1;</script>",
        "</head><body>Hi</body></html>"
    ));
    assert_eq!(d.title, b"My Page");
    assert_eq!(d.metas.len(), 2);
    match &d.metas[0].data {
        ElementData::Meta { name, content, http_equiv } => {
            assert_eq!(
                (name.as_deref(), content.as_deref(), http_equiv.as_deref()),
                (Some(&b"author"[..]), Some(&b"Me"[..]), None)
            );
        }
        _ => panic!("not a meta"),
    }
    match &d.metas[1].data {
        ElementData::Meta { http_equiv, content, .. } => {
            assert_eq!((http_equiv.as_deref(), content.as_deref()), (Some(&b"refresh"[..]), Some(&b"5"[..])));
        }
        _ => panic!("not a meta"),
    }
    assert_eq!(d.links.len(), 2);
    match &d.links[0].data {
        ElementData::Link { title, forward, href, href_absolute } => {
            assert_eq!(title.as_deref(), Some(&b"Two"[..]));
            assert!(*forward);
            assert_eq!(href.as_deref(), Some(&b"two.htm"[..]));
            assert_eq!(href_absolute.clone().unwrap(), format!("{BASE}|two.htm").into_bytes());
        }
        _ => panic!("not a link"),
    }
    assert!(matches!(d.links[1].data, ElementData::Link { forward: false, .. }), "REV makes a backward link");
    assert_eq!(d.get_base_url(), Some(b"sc4://other/base.htm".to_vec()));
    assert_eq!(*env.bases.borrow(), [BASE, "sc4://other/base.htm"]);
    assert_eq!(tree(&d), "\"Hi\"");
}

/// A head without its end tag ends at the first body token; the body tag may be missing too.
#[test]
fn head_and_body_tags_are_optional() {
    let (d, _) = parse("<html><head><title>T</title><p>para</p></html>");
    assert_eq!(d.title, b"T");
    assert_eq!(tree(&d), "P[\"para\"]");
    let (d, _) = parse("<html>text only");
    assert_eq!(tree(&d), "\"text only\"");
    let (d, _) = parse("<html>");
    assert_eq!(tree(&d), "");
    let (d, _) = parse("<HTML><BODY>Upper</BODY></HTML>");
    assert_eq!(tree(&d), "\"Upper\"");
}

/// A `<!DOCTYPE HTML ...>` declaration is followed by the HTML document. Any other declaration, or an HTML
/// declaration not followed by `<HTML>`, fails the parse and leaves no body.
#[test]
fn doctype_declarations() {
    let (d, _, ok) =
        parse_with(Env::default(), "<!DOCTYPE HTML PUBLIC \"-//W3C//DTD HTML 3.2//EN\">\n<html><body>x</body></html>");
    assert!(ok);
    assert_eq!(tree(&d), "\"x\"");
    let (d, _, ok) = parse_with(Env::default(), "<!doctype html><html><body>y</body></html>");
    assert!(ok);
    assert_eq!(tree(&d), "\"y\"");
    let (d, _, ok) = parse_with(Env::default(), "<!DOCTYPE svg><html><body>z</body></html>");
    assert!(!ok);
    assert!(d.body.is_none());
    let (d, _, ok) = parse_with(Env::default(), "<!DOCTYPE HTML><body>z</body>");
    assert!(!ok);
    assert!(d.body.is_none());
}

/// The DOCTYPE token keeps the attribute list of the tag before it (the declaration's own text is not split into
/// attributes), and a "DTD HTML" key ending in `//xx` gives the document language.
#[test]
fn doctype_language_comes_from_the_kept_attribute_list() {
    let env: Rc<dyn HtmlEnv> = Rc::new(Env::default());
    let mut d = HTMLDocument::with_env(env);
    d.init(BASE.as_bytes());
    d.attributes = vec![(b"-//W3C//dtd html 3.2 Final//EN".to_vec(), Vec::new())];
    assert!(d.parse_sgml_elements(b"<!DOCTYPE HTML PUBLIC><html><body>x</body></html>"));
    assert_eq!(d.doctype_language, b"EN");
    assert_eq!(tree(&d), "\"x\"");
    // A fresh document has no such attribute: the language stays empty.
    let (d, _) = parse("<!DOCTYPE HTML PUBLIC \"-//W3C//DTD HTML 3.2//EN\"><html></html>");
    assert!(d.doctype_language.is_empty());
}

/// `set_document` parses the text like `parse_sgml_elements` and keeps it for `get_document`.
#[test]
fn set_document_parses_and_keeps_the_text() {
    let env: Rc<dyn HtmlEnv> = Rc::new(Env::default());
    let mut d = HTMLDocument::with_env(env);
    d.init(BASE.as_bytes());
    assert!(d.set_document(page("<p>second</p>").as_bytes()));
    assert_eq!(tree(&d), "P[\"second\"]");
    assert_eq!(d.get_document(), page("<p>second</p>").as_bytes());
}

// ---------------------------------------------------------------------------
// Body attributes and text
// ---------------------------------------------------------------------------

/// BODY's BGCOLOR is kept raw (opaque), LINK/VLINK/ALINK and TEXT are converted to native colours, BACKGROUND is
/// requested as an image for the body, BGPROPERTIES fixes the background.
#[test]
fn body_attributes() {
    let (d, env) = parse(concat!(
        "<html><body bgcolor=\"#102030\" link=lime vlink=\"#FF0000\" alink=navy text=white ",
        "background=\"bg.png\" bgproperties=fixed>Text</body></html>"
    ));
    let body = d.body.as_ref().unwrap();
    match &body.data {
        ElementData::Body { bgcolor, link, vlink, alink, fixed_background, .. } => {
            assert_eq!(*bgcolor, Some(0xFF10_2030));
            assert_eq!((*link, *vlink, *alink), (native(0, 255, 0), native(255, 0, 0), native(0, 0, 128)));
            assert!(*fixed_background);
        }
        _ => panic!("not a body"),
    }
    assert_eq!(*env.requests.borrow(), [(body.id, format!("{BASE}|bg.png"))]);
    let s = &segments(&d)[0];
    assert_eq!(s.color, native(255, 255, 255));
    assert!(!s.link_color);
}

/// Without any colour attribute the body uses the static link colours; an invalid colour keeps opaque black.
#[test]
fn body_defaults_and_invalid_colours() {
    let (d, _) = parse("<html><body bgcolor=\"#12345\" link=\"chartreuse\">x</body></html>");
    match &d.body.as_ref().unwrap().data {
        ElementData::Body { bgcolor, link, vlink, alink, .. } => {
            assert_eq!(*bgcolor, Some(0xFF00_0000), "an invalid BGCOLOR leaves opaque black");
            assert_eq!(*link, native(0, 0, 0));
            assert_eq!((*vlink, *alink), (static_colors().visited, static_colors().active));
        }
        _ => panic!("not a body"),
    }
}

/// Entities are decoded inside the body text and non-breaking spaces are not folded.
#[test]
fn entities_in_body_text() {
    let (d, _) = parse(&page("A  &amp; B &lt;tag&gt; &#65;&#x42; &copy; &bogus; a&nbsp;&nbsp;b tail &amp no-semi"));
    assert_eq!(
        String::from_utf8(segments(&d)[0].text.clone()).unwrap(),
        "A & B <tag> AB © ? a\u{a0}\u{a0}b tail &amp no-semi"
    );
}

/// Comments in the body vanish, also when they hide tags or are never closed.
#[test]
fn comments_in_the_body() {
    let (d, _) = parse("<html><body>a<!-- <b>hidden</b> -->b<!-- never closed </body></html>");
    assert_eq!(tree(&d), "\"ab\"");
}

// ---------------------------------------------------------------------------
// Inline formatting
// ---------------------------------------------------------------------------

/// Font style tags set the style bits (B 1, I 2, U 4, STRIKE 8), TT switches to the fixed face, BIG and SMALL pick
/// size-table entries 4 and 2; styles nest and are restored on the end tag. The text goes into the parent.
#[test]
fn font_style_tags_and_nesting() {
    let (d, env) = parse(&page("<b>b<i>bi<u>biu</u></i></b><strike>s</strike><tt>t</tt><big>B</big><small>S</small>n"));
    assert_eq!(tree(&d), r#""b" "bi" "biu" "s" "t" "B" "S" "n""#);
    assert_eq!(
        env.fonts(),
        [
            arial(14, 1),
            arial(14, 3),
            arial(14, 7),
            arial(14, 8),
            ("courier new".into(), 0, 14, 0),
            arial(18, 0),
            arial(12, 0),
            arial(14, 0)
        ]
    );
}

/// A font handed out by the font system gets its style reset and then set to the segment's style bits.
#[test]
fn acquired_fonts_get_the_segment_style() {
    let (d, env, _) = parse_with(Env { known_faces: vec!["arial"], ..Default::default() }, &page("<b><u>x</u></b>"));
    assert!(segments(&d)[0].font.is_some());
    let fonts = env.handed.borrow();
    assert_eq!(*fonts[0].styles.borrow(), [(u32::MAX, false), (5, true)]);
}

/// FONT SIZE is an index into the size table, absolute or relative to 3 (`+n`, `-n`), clamped to 0..6; COLOR is a
/// native colour that is no longer a link colour; FACE is a face list tried before the defaults.
#[test]
fn font_tag_attributes() {
    let (d, env) = parse(&page(concat!(
        "<font size=+1>a</font><font size=-2>b</font><font size=7>c</font><font size=0>d</font>",
        "<font size=-9>e</font><font size=+9>f</font><font size=junk>g</font>",
        "<font color=red>h</font><font face=\"Verdana,Tahoma\">i</font>"
    )));
    let sizes: Vec<u32> = env.fonts().iter().filter(|f| f.0 == "arial").map(|f| f.2).collect();
    assert_eq!(sizes, [18, 10, 36, 8, 8, 36, 8, 14]);
    let segs = segments(&d);
    assert_eq!(segs[7].color, native(255, 0, 0));
    assert_eq!(segs[0].color, static_colors().default);
    // The face list in a fresh document: both names tried, then the type-0 default with no name.
    let (_, env) = parse(&page("<font face=\"Verdana,Tahoma\">i</font>"));
    assert_eq!(env.fonts(), [("Verdana".into(), 0, 14, 0), ("Tahoma".into(), 0, 14, 0), (String::new(), 0, 14, 0)]);
}

/// Phrase elements: EM/CITE/DFN italic, STRONG bold, CODE/SAMP/KBD/VAR fixed-width, ABBR/ACRONYM unstyled.
#[test]
fn phrase_elements() {
    let (d, env) = parse(&page(concat!(
        "<em>1</em><cite>2</cite><dfn>3</dfn><strong>4</strong><code>5</code><samp>6</samp>",
        "<kbd>7</kbd><var>8</var><abbr>9</abbr><acronym>10</acronym>"
    )));
    assert_eq!(segments(&d).len(), 10);
    let f = env.fonts();
    assert_eq!(&f[..4], &[arial(14, 2), arial(14, 2), arial(14, 2), arial(14, 1)]);
    assert!(f[4..8].iter().all(|x| *x == ("courier new".into(), 0, 14, 0)));
    assert_eq!(&f[8..], &[arial(14, 0), arial(14, 0)]);
}

/// An element whose end tag never comes swallows the rest of the page but keeps what it parsed.
#[test]
fn unclosed_font_style_runs_to_the_end() {
    let (d, env) = parse(&page("<b>bold to the end <i>and italic"));
    assert_eq!(tree(&d), r#""bold to the end " "and italic""#);
    assert_eq!(env.fonts(), [arial(14, 1), arial(14, 3)]);
}

/// Mismatched end tags: the element skips forward to its own end tag.
#[test]
fn mismatched_end_tags_skip_forward() {
    let (d, _) = parse(&page("<b>x</i>lost</b>after"));
    assert_eq!(tree(&d), r#""x" "after""#);
}

// ---------------------------------------------------------------------------
// Links, images and simple elements
// ---------------------------------------------------------------------------

/// An anchor with HREF gets the absolute URL, the unvisited (or visited) link colour and underline; NAME registers
/// it for `find_anchor` (case sensitive). Text inside an anchor is marked as link-coloured.
#[test]
fn anchors_and_named_targets() {
    let env = Env { visited: vec!["sc4://html/help/index.htm|seen.htm"], ..Default::default() };
    let (d, env, _) = parse_with(
        env,
        "<html><body><a href=\"next.htm\" name=n1>Next</a> <a href=seen.htm>Seen</a><a name=top>Top</a></body></html>",
    );
    assert_eq!(tree(&d), r#"A["Next"] " " A["Seen"] A["Top"]"#);
    let body = d.body.as_ref().unwrap();
    let ids: Vec<u32> = body.children.iter().filter(|e| e.obj_type == obj::ANCHOR).map(|e| e.id).collect();
    match &body.children[0].data {
        ElementData::Anchor { href, href_absolute, name } => {
            assert_eq!(href.as_deref(), Some(&b"next.htm"[..]));
            assert_eq!(href_absolute.clone().unwrap(), format!("{BASE}|next.htm").into_bytes());
            assert_eq!(name.as_deref(), Some(&b"n1"[..]));
        }
        _ => panic!("not an anchor"),
    }
    let segs = segments(&d);
    assert_eq!((segs[0].color, segs[0].link_color), (static_colors().unvisited, true));
    assert_eq!((segs[1].color, segs[1].link_color), (static_colors().default, false));
    assert_eq!(segs[2].color, static_colors().visited);
    assert_eq!((segs[3].color, segs[3].link_color), (static_colors().default, true));
    let styles: Vec<u32> = env.fonts().iter().map(|f| f.3).collect();
    assert_eq!(styles, [4, 0, 4, 0]);
    assert_eq!(d.find_anchor(b"n1"), Some(ids[0]));
    assert_eq!(d.find_anchor(b"top"), Some(ids[2]));
    assert_eq!(d.find_anchor(b"TOP"), None);
    assert_eq!(d.find_anchor(b"missing"), None);
    assert!(body.children[0].selectable() && !body.children[3].selectable());
}

/// An anchor's link colour follows a later `set_link_color` on the tree; other text keeps its colour.
#[test]
fn set_link_color_reaches_link_text_only() {
    let (d, _) = parse(&page("<a href=x>in</a>out"));
    let mut body = d.body.clone().unwrap();
    body.set_link_color(0x1234);
    let mut colors = Vec::new();
    body.walk(&mut |e| {
        if let ElementData::Text(t) = &e.data {
            colors.push(t.color);
        }
    });
    assert_eq!(colors, [0x1234, static_colors().default]);
}

/// Without a base URL nothing is made absolute: anchors keep only the HREF and images request an empty URL.
#[test]
fn without_a_base_url_urls_stay_relative() {
    let env = Rc::new(Env::default());
    let mut d = HTMLDocument::with_env(env.clone());
    assert!(d.parse_sgml_elements(page("<a href=\"x.htm\">X</a><img src=\"p.png\">").as_bytes()));
    let body = d.body.as_ref().unwrap();
    assert!(matches!(&body.children[0].data, ElementData::Anchor { href_absolute: None, href: Some(_), .. }));
    assert_eq!(*env.requests.borrow(), [(body.children[1].id, String::new())]);
}

/// An unclosed anchor is dropped with its content, and its failure ends the body.
#[test]
fn unclosed_anchor_is_dropped() {
    let (d, _) = parse(&page("before<a href=x>never closed<p>para"));
    assert_eq!(tree(&d), "\"before\"");
}

/// IMG reads SRC (required), ALT, WIDTH, HEIGHT and ALIGN, takes the current output style and requests its image
/// with the absolute URL.
#[test]
fn images() {
    let (d, env) = parse(&page(concat!(
        "<img src=\"pic.png\" alt=\"A picture\" width=32 height=\"16\" align=top>",
        "<div align=right><img src=b.png align=middle></div><img src=c.png>"
    )));
    let imgs = all_of(&d, obj::IMG);
    assert_eq!(imgs.len(), 3);
    match &imgs[0].data {
        ElementData::Img { alt, width, height, align, output_style, bitmap } => {
            assert_eq!(alt.as_deref(), Some(&b"A picture"[..]));
            assert_eq!((*width, *height, *align, *output_style), (32, 16, 2, 0));
            assert!(bitmap.is_none());
        }
        _ => panic!("not an image"),
    }
    assert_eq!(imgs[0].img_get_height(), (0, 16));
    assert!(matches!(imgs[1].data, ElementData::Img { align: 3, output_style: 2, .. }));
    assert!(matches!(imgs[2].data, ElementData::Img { align: 4, width: 0, height: 0, .. }));
    let urls: Vec<String> = env.requests.borrow().iter().map(|r| r.1.clone()).collect();
    assert_eq!(urls, [format!("{BASE}|pic.png"), format!("{BASE}|b.png"), format!("{BASE}|c.png")]);
    assert_eq!(env.requests.borrow()[0].0, imgs[0].id);
}

/// Setting an image's bitmap fills a missing width or height from the bitmap and reports a size change.
#[test]
fn image_bitmap_sizes() {
    let mut img = HTMLElement::img();
    assert!(!img.img_set_bitmap(None, (5, 5)));
    assert!(img.img_set_bitmap(Some(MemBuffer::new(8, 4)), (8, 4)));
    assert!(matches!(img.data, ElementData::Img { width: 8, height: 4, .. }));
    assert!(!img.img_set_bitmap(Some(MemBuffer::new(9, 9)), (9, 9)), "a set size is kept");
    assert_eq!(img.img_get_height(), (4, 4));
    if let ElementData::Img { align, .. } = &mut img.data {
        *align = 3;
    }
    assert_eq!(img.img_get_height(), (2, 4));
    assert_eq!(HTMLElement::new(obj::BR).img_get_height(), (0, 0));
}

/// An IMG without SRC fails, which ends the body: the rest of the page is not parsed.
#[test]
fn image_without_src_ends_the_body() {
    let (d, env) = parse(&page("before<img alt=x>after"));
    assert_eq!(tree(&d), "\"before\"");
    assert!(env.requests.borrow().is_empty());
}

/// BR and HR are leaf elements; HR reads ALIGN, SIZE and a WIDTH whose `%` marks a percentage.
#[test]
fn line_breaks_and_rules() {
    let (d, _) = parse(&page("a<br>b<hr align=left size=3 width=\"50%\"><hr><hr width=120 align=center>"));
    assert_eq!(tree(&d), r#""a" BR "b" HR HR HR"#);
    let hrs = all_of(&d, obj::HR);
    assert!(matches!(hrs[0].data, ElementData::Hr { align: 0, size: 3, width: 50, percent: 1 }));
    assert!(matches!(hrs[1].data, ElementData::Hr { align: 3, size: 1, width: 100, .. }));
    assert!(matches!(hrs[2].data, ElementData::Hr { align: 4, width: 120, .. }));
}

/// Paragraphs hold inline content, are kept when empty, and a new block ends an unclosed one.
#[test]
fn paragraphs() {
    let (d, _) = parse(&page("<p>One<p>Two</p><p></p><p>Three<h1>H</h1>"));
    assert_eq!(tree(&d), r#"P["One"] P["Two"] P P["Three"] H["H"]"#);
}

/// Headings use the header font of their level and are dropped when empty.
#[test]
fn headings() {
    let (d, env) = parse(&page("<h1>One</h1><h2></h2><h3>Three</h3><h6>Six</h6>"));
    assert_eq!(tree(&d), r#"H["One"] H["Three"] H["Six"]"#);
    let sizes: Vec<(u32, u32)> = env.fonts().iter().map(|f| (f.2, f.3)).collect();
    assert_eq!(sizes, [(HEADER_FONT_SIZE[0], 1), (HEADER_FONT_SIZE[2], 1), (HEADER_FONT_SIZE[5], 1)]);
}

/// A heading closed by another level's end tag skips forward to its own end tag.
#[test]
fn heading_with_wrong_end_tag() {
    let (d, _) = parse(&page("<h1>a</h2>skipped</h1>after"));
    assert_eq!(tree(&d), r#"H["a"] "after""#);
}

/// PRE text keeps its spaces and line ends and uses the fixed-width face.
#[test]
fn preformatted_text() {
    let (d, env) = parse(&page("<pre>a\n  b\r\nc</pre>x"));
    assert_eq!(tree(&d), r#""a\n  b\nc" "x""#);
    let segs = segments(&d);
    assert!(segs[0].pre && !segs[1].pre);
    assert_eq!(env.fonts(), [("courier new".into(), 0, 14, 0), arial(14, 0)]);
}

// ---------------------------------------------------------------------------
// Blocks
// ---------------------------------------------------------------------------

/// DIV and CENTER hold flow content with an output style (CENTER 1, RIGHT 2) inherited by nested elements.
#[test]
fn divisions_and_centering() {
    let (d, _) =
        parse(&page("<div align=center>c<p>p</p></div><center>x</center><div align=RIGHT>r</div><div>l</div>"));
    assert_eq!(tree(&d), r#"DIV["c" P["p"]] DIV["x"] DIV["r"] DIV["l"]"#);
    let styles: Vec<i32> = segments(&d).iter().map(|s| s.output_style).collect();
    assert_eq!(styles, [1, 1, 1, 2, 0]);
}

/// BLOCKQUOTE keeps block and inline content and is dropped when empty.
#[test]
fn blockquotes() {
    let (d, _) = parse(&page("<blockquote>q<p>p</p><script>s</script></blockquote><blockquote></blockquote>z"));
    assert_eq!(tree(&d), r#"BLOCKQUOTE["q" P["p"]] "z""#);
}

/// Unordered list items get a shared bullet image and a hanging indent; ordered items get a right-aligned number.
/// List numbers count the lists of each kind.
#[test]
fn unordered_and_ordered_lists() {
    let (d, _) = parse(&page("<ul><li>One<li>Two</ul><ol><li>A<li>B</li></ol><ul><li>x</ul>"));
    assert_eq!(
        tree(&d),
        r#"UL[LI[IMG HANG "One"] LI[IMG HANG "Two"]] OL[LI[" 1. " HANG "A"] LI[" 2. " HANG "B"]] UL[LI[IMG HANG "x"]]"#
    );
    let numbers: Vec<i32> = d
        .body
        .as_ref()
        .unwrap()
        .children
        .iter()
        .map(|e| match e.data {
            ElementData::List { number } => number,
            _ => -1,
        })
        .collect();
    assert_eq!(numbers, [0, 0, 1]);
    assert_eq!((d.ul_count, d.ol_count), (2, 1));
    // The bullet is 7 pixels for the 14-pixel default font, in a (7 + 4) x (7 + 2) image.
    let bullet = &all_of(&d, obj::IMG)[0];
    assert!(matches!(bullet.data, ElementData::Img { width: 11, height: 9, bitmap: Some(_), .. }));
}

/// Bullets are made once per size, style and colour (shared by every later list item that matches), with the
/// default grey background when the body has no colour.
#[test]
fn bullet_buffers_are_shared() {
    let (d, env) = parse("<html><body text=\"#0A0B0C\"><ul><li>a<li>b</ul><ul><li>c</ul></body></html>");
    assert_eq!(*env.bullets.borrow(), [(0, 7, native(10, 11, 12), None)]);
    let bullets = all_of(&d, obj::IMG);
    assert_eq!(bullets.len(), 3);
    let bitmaps: Vec<BufferHandle> = bullets
        .iter()
        .filter_map(|b| match &b.data {
            ElementData::Img { bitmap, .. } => bitmap.clone(),
            _ => None,
        })
        .collect();
    assert!(bitmaps.windows(2).all(|w| Rc::ptr_eq(&w[0], &w[1])));
}

/// Lists nest inside list items.
#[test]
fn nested_lists() {
    let (d, _) = parse(&page("<ol><li>a<ul><li>b</ul><li>c</ol>"));
    assert_eq!(tree(&d), r#"OL[LI[" 1. " HANG "a" UL[LI[IMG HANG "b"]]] LI[" 2. " HANG "c"]]"#);
}

/// An empty list is dropped (its count restored) and fails, which ends the body.
#[test]
fn empty_list_ends_the_body() {
    let (d, _) = parse(&page("x<ul></ul><p>after</p>"));
    assert_eq!(tree(&d), "\"x\"");
    assert_eq!(d.ul_count, 0);
}

/// Definition lists hold DT and DD items with inline content; empty items are dropped.
#[test]
fn definition_lists() {
    let (d, _) = parse(&page("<dl><dt>Term<dd>Meaning<dt></dt><dd>More</dd></dl>"));
    assert_eq!(tree(&d), r#"DL[DT["Term"] DD["Meaning"] DD["More"]]"#);
}

/// Forms hold inline content; INPUT is a leaf; SELECT keeps its OPTIONs (an empty SELECT is dropped); TEXTAREA,
/// BUTTON and LABEL contents are skipped.
#[test]
fn forms_and_controls() {
    let (d, _) = parse(&page(concat!(
        "<form><input type=text name=a>label<select name=s><option>One<option>Two</select>",
        "<select></select><select><option></option></select>",
        "<textarea>t</textarea><button>b</button><label>l</label><p>in</p></form><form></form>"
    )));
    assert_eq!(tree(&d), r#"FORM[INPUT "label" SELECT[OPTION["One"] OPTION["Two"]] P["in"]]"#);
}

/// MAP holds AREAs (SHAPE: DEFAULT 1, RECT 2, CIRCLE 3, POLY 4, else 0) or block content and keeps its NAME.
#[test]
fn image_maps() {
    let (d, _) = parse(&page(
        "<map name=\"nav\"><area shape=\"rect\" href=a><area shape=CIRCLE><area shape=poly><area shape=default><area shape=oval><area></map><map name=b><p>x</p></map>",
    ));
    assert_eq!(tree(&d), r#"MAP[AREA AREA AREA AREA AREA AREA] MAP[P["x"]]"#);
    let body = d.body.as_ref().unwrap();
    assert!(matches!(&body.children[0].data, ElementData::Map { name: Some(n) } if n == b"nav"));
    let shapes: Vec<i32> = all_of(&d, obj::AREA)
        .iter()
        .map(|a| match a.data {
            ElementData::Area { shape } => shape,
            _ => -1,
        })
        .collect();
    assert_eq!(shapes, [2, 3, 4, 1, 0, 0]);
}

/// SPAN styles: `color` as raw `#hex` or native `rgb()`, `text-decoration` none/underline/line-through,
/// `font-family` (lower-cased); `font-size` keeps the current size. Unknown or broken declarations are ignored.
#[test]
fn span_styles() {
    let (d, env) = parse(&page(concat!(
        "<span style=\"color: #FF8000; text-decoration: underline\">a</span>",
        "<span style=\"COLOR:rgb(1, 2, 3);text-decoration:line-through\">b</span>",
        "<a href=x><span style=\"text-decoration: none\">c</span></a>",
        "<span style=\"font-family: Verdana, Arial; font-size: 30px\">d</span>",
        "<span style=\"color; ;;:; color: #zz; color: rgb(1,2\">e</span>",
        "<span>f</span>"
    )));
    assert_eq!(tree(&d), r#"SPAN["a"] SPAN["b"] A[SPAN["c"]] SPAN["d"] SPAN["e"] SPAN["f"]"#);
    let segs = segments(&d);
    assert_eq!(segs[0].color, 0x00FF_8000, "a hex colour is used as it is");
    assert_eq!(segs[1].color, native(1, 2, 3));
    assert_eq!(segs[4].color, static_colors().default);
    let f = env.fonts();
    assert_eq!(f[0], arial(14, 4));
    assert_eq!(f[1], arial(14, 8));
    assert_eq!(f[2].3, 0, "text-decoration none removes the link underline");
    assert_eq!(&f[3..6], &[("verdana".into(), 0, 14, 0), (" arial".into(), 0, 14, 0), (String::new(), 0, 14, 0)]);
    assert_eq!(f[6], arial(14, 0));
}

/// An unclosed SPAN is dropped and ends the body.
#[test]
fn unclosed_span_is_dropped() {
    let (d, _) = parse(&page("x<span>never closed"));
    assert_eq!(tree(&d), "\"x\"");
}

/// BLINK is a container and marks the process-wide "blinking present" flag.
#[test]
fn blinking_text() {
    let (d, _) = parse(&page("<blink>b</blink>"));
    assert_eq!(tree(&d), r#"BLINK["b"]"#);
    assert!(HTMLDocument::is_blinking_present());
}

/// SCRIPT, OBJECT, NOSCRIPT, Q, SUB, SUP, BDO, FIELDSET and ADDRESS contents are skipped in the body. DIR and MENU
/// are not in the block start set, so the body passes their tags over like unknown tags and keeps their text.
#[test]
fn skipped_elements() {
    let (d, _) = parse(&page(concat!(
        "a<script>var x = 1;</script><object>o</object><noscript>n</noscript><q>q</q><sub>1</sub><sup>2</sup>",
        "<bdo>r</bdo><fieldset>f</fieldset><address>ad</address><dir>d</dir><menu>m</menu>b"
    )));
    assert_eq!(tree(&d), r#""a" "d" "m" "b""#);
}

/// Unknown tags are passed over; their text content stays.
#[test]
fn unknown_tags_are_ignored() {
    let (d, _) = parse(&page("a<marquee>b</marquee><x-custom attr>c"));
    assert_eq!(tree(&d), r#""a" "b" "c""#);
}

// ---------------------------------------------------------------------------
// Tables
// ---------------------------------------------------------------------------

/// Table, row and cell attributes: BORDER, WIDTH (percent or pixels), CELLPADDING, CELLSPACING, BGCOLOR (table to
/// row to cell), VALIGN, NOWRAP and ALIGN (the cell content's output style). CAPTION is skipped; only TD cells are
/// listed in the row's cells.
#[test]
fn table_attributes() {
    let (d, _) = parse(&page(concat!(
        "<table border=1 width=\"80%\" cellpadding=2 cellspacing=3 bgcolor=blue><caption>c</caption>",
        "<tr bgcolor=red><td valign=top width=40 nowrap align=right>a</td><th>h</th><td valign=Baseline>z</td></tr>",
        "<tr><td bgcolor=\"#010203\">b</td></tr></table>"
    )));
    assert_eq!(tree(&d), r#"TABLE[TR[TD["a"] TH["h"] TD["z"]] TR[TD["b"]]]"#);
    let t = &d.body.as_ref().unwrap().children[0];
    match &t.data {
        ElementData::Table { border, width, cellpadding, cellspacing, bgcolor, has_bgcolor, rows, .. } => {
            assert_eq!(*border, 1);
            assert_eq!(*width, Length { percent: 1, value: 80 });
            assert_eq!(*cellpadding, Length { percent: 0, value: 2 });
            assert_eq!(*cellspacing, Length { percent: 0, value: 3 });
            assert_eq!((*bgcolor, *has_bgcolor), (native(0, 0, 255), true));
            assert_eq!(*rows, [0, 1]);
        }
        _ => panic!("not a table"),
    }
    let r0 = &t.children[0];
    assert!(
        matches!(&r0.data, ElementData::Tr { cells, bgcolor, has_bgcolor: true } if *cells == [0, 2] && *bgcolor == native(255, 0, 0))
    );
    match &r0.children[0].data {
        ElementData::Td { valign, width, bgcolor, has_bgcolor, nowrap } => {
            assert_eq!(
                (*valign, *width, *bgcolor, *has_bgcolor, *nowrap),
                (1, Length { percent: 0, value: 40 }, native(255, 0, 0), true, true)
            );
        }
        _ => panic!("not a cell"),
    }
    assert!(matches!(r0.children[2].data, ElementData::Td { valign: 4, nowrap: false, .. }));
    let r1 = &t.children[1];
    assert!(
        matches!(r1.data, ElementData::Tr { bgcolor, has_bgcolor: true, .. } if bgcolor == native(0, 0, 255)),
        "the table background"
    );
    assert!(matches!(r1.children[0].data, ElementData::Td { bgcolor, .. } if bgcolor == native(1, 2, 3)));
    let styles: Vec<i32> = segments(&d).iter().map(|s| s.output_style).collect();
    assert_eq!(styles, [2, 0, 0, 0]);
}

/// THEAD, TFOOT and TBODY rows all end up in the table, in that order; COL elements and a COLGROUP without an end
/// tag are skipped; text outside the cells is dropped; empty rows are not kept.
#[test]
fn table_sections() {
    let (d, _) = parse(&page(concat!(
        "<table><thead><tr><th>H</th></tr></thead><tfoot><tr><td>F</td></tr></tfoot>",
        "<tbody><tr><td>B</td></tr><tr></tr></tbody></table>",
        "<table><colgroup><col><col><tr><td>x</td></tr></table>",
        "<table>loose<col><tr><td>y</td></tr></table>"
    )));
    assert_eq!(tree(&d), r#"TABLE[TR[TH["H"]] TR[TD["F"]] TR[TD["B"]]] TABLE[TR[TD["x"]]] TABLE[TR[TD["y"]]]"#);
    assert!(
        matches!(&d.body.as_ref().unwrap().children[0].data, ElementData::Table { rows, .. } if *rows == [0, 1, 2])
    );
}

/// Tables nest in cells; cells hold block content.
#[test]
fn nested_tables() {
    let (d, _) = parse(&page("<table><tr><td><table><tr><td>in</td></tr></table><p>p</p></td></tr></table>"));
    assert_eq!(tree(&d), r#"TABLE[TR[TD[TABLE[TR[TD["in"]]] P["p"]]]]"#);
}

/// A table without its end tag is dropped and ends the body.
#[test]
fn unclosed_table_is_dropped() {
    let (d, _) = parse(&page("x<table><tr><td>cell"));
    assert_eq!(tree(&d), "\"x\"");
}

// ---------------------------------------------------------------------------
// Resilience
// ---------------------------------------------------------------------------

/// Broken markup in many shapes parses to some tree without a panic.
#[test]
fn malformed_pages_do_not_panic() {
    let cases = [
        "<",
        ">",
        "<>",
        "</>",
        "<<>>",
        "<html",
        "<html><",
        "<html><body><",
        "<html><body></",
        "<html><body><b",
        "<html><body>&",
        "<html><body>&#",
        "<html><body>&#x;",
        "<html><body>&#99999999999999999999;",
        "<html><body><table>",
        "<html><body><table><tr>",
        "<html><body><table><tr><td>",
        "<html><body><table></td>",
        "<html><body><ul><li>",
        "<html><body><ol><li><li><li>",
        "<html><body><dl><dt>",
        "<html><body><dl><dd>",
        "<html><body><select><option>",
        "<html><body><map><area>",
        "<html><body><font size=>x",
        "<html><body><font size=+>x</font>",
        "<html><body><font size=-->x</font>",
        "<html><body><span style=>x</span>",
        "<html><body><span style=\":::;;;\">x</span>",
        "<html><body><hr width=%>",
        "<html><body><hr width=\"%%\">",
        "<html><body><img src>",
        "<html><body><a href>x</a>",
        "<html><body><a name>x</a>",
        "<html><head>",
        "<html><head><title>",
        "<html><head><title></head>",
        "<html><head><base>",
        "<html><head><link href>",
        "<html><head><meta content>",
        "<html><head><style>",
        "<html><head><script>",
        "<!DOCTYPE",
        "<!DOCTYPE>",
        "<!DOCTYPE HTML",
        "<!DOCTYPE HTML>",
        "<!-- only a comment -->",
        "<!--",
        "<html><body><!--",
        "<html><body><p><p><p></p></p></p>",
        "<html><body></b></i></u></font></a></table></ul></html>",
        "<html><body><td>stray cell</td><tr>stray row</tr><li>stray item</li>",
        "\0\0\0",
        "<html>\0<body>\0x",
        "<html><body>\u{e9}\u{20ac}\u{1F600}<b>\u{e9}</b>",
        "<html><body><a href=\"\u{e9}\">\u{e9}</a>",
        "<html><body><table><caption>",
        "<html><body><table><colgroup>",
        "<html><body><table><thead><tr><td>",
        "<html><body><table><tbody>",
        "<html><body><table><tfoot>",
        "<html><body><form>",
        "<html><body><blockquote>",
        "<html><body><div>",
        "<html><body><center>",
        "<html><body><pre>",
        "<html><body><h1>",
        "<html><body><blink>",
    ];
    for c in cases {
        let env = Rc::new(Env::default());
        let mut d = HTMLDocument::with_env(env.clone());
        d.init(BASE.as_bytes());
        let _ = d.parse_sgml_elements(c.as_bytes());
        // Parsing truncated byte strings (cut inside a UTF-8 sequence) is safe too.
        for cut in 0..c.len() {
            let mut d = HTMLDocument::with_env(env.clone());
            d.init(BASE.as_bytes());
            let _ = d.parse_sgml_elements(&c.as_bytes()[..cut]);
        }
    }
}

/// Raw bytes that are not valid UTF-8 parse without a panic, inside text, tags and attribute values.
#[test]
fn invalid_utf8_does_not_panic() {
    let pages: [&[u8]; 4] = [
        b"<html><body>\xff\xfe\xc3<b>\xe2\x82</b>\xf0\x9f</body></html>",
        b"<html><body><a href=\"\xc3\">\xff</a></body></html>",
        b"<html><body \xff=\xfe><p \xc3>\xc3</p>",
        b"<\xc3\xa9><\xff",
    ];
    for p in pages {
        let env: Rc<dyn HtmlEnv> = Rc::new(Env::default());
        let mut d = HTMLDocument::with_env(env);
        d.init(BASE.as_bytes());
        let _ = d.parse_sgml_elements(p);
    }
}

/// A large page (thousands of paragraphs, list items, rows and links) parses completely.
#[test]
fn huge_page_parses_completely() {
    let mut s = String::from("<html><body>");
    for i in 0..2000 {
        s.push_str(&format!("<p>Paragraph {i} with <b>bold</b> &amp; <a href=\"p{i}.htm\" name=\"n{i}\">link</a></p>"));
    }
    s.push_str("<ul>");
    for i in 0..500 {
        s.push_str(&format!("<li>item {i}"));
    }
    s.push_str("</ul><table>");
    for i in 0..300 {
        s.push_str(&format!("<tr><td>{i}</td><td>x</td></tr>"));
    }
    s.push_str("</table>");
    s.push_str(&"word ".repeat(20_000));
    s.push_str("</body></html>");
    let (d, env) = parse(&s);
    let body = d.body.as_ref().unwrap();
    assert_eq!(body.children.len(), 2000 + 1 + 1 + 1);
    assert_eq!(d.anchors.len(), 2000);
    assert_eq!(d.find_anchor(b"n1999"), Some(all_of(&d, obj::ANCHOR)[1999].id));
    assert_eq!(body.children[2000].child_count(), 500);
    assert!(matches!(&body.children[2001].data, ElementData::Table { rows, .. } if rows.len() == 300));
    if let ElementData::Text(t) = &body.children[2002].data {
        assert_eq!(t.text.len(), 5 * 20_000);
    } else {
        panic!("not the trailing text");
    }
    assert_eq!(env.fonts.borrow().len(), segments(&d).len());
    // Element ids are unique.
    let mut ids = Vec::new();
    body.walk(&mut |e| ids.push(e.id));
    let n = ids.len();
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), n);
}

/// Deep nesting of inline, block, list and table elements (within `MAX_NESTING`) parses with the structure intact.
/// Runs on its own thread with a known stack, since every nesting level is a few recursive parser calls.
#[test]
fn deeply_nested_pages_parse() {
    std::thread::Builder::new()
        .stack_size(16 << 20)
        .spawn(|| {
            const DEPTH: usize = 100;
            let html = format!(
                "<html><body>{}deep{}{}x{}{}y{}{}z{}</body></html>",
                "<b><i>".repeat(DEPTH / 2),
                "</i></b>".repeat(DEPTH / 2),
                "<div>".repeat(DEPTH),
                "</div>".repeat(DEPTH),
                "<ul><li>".repeat(DEPTH),
                "</ul>".repeat(DEPTH),
                "<table><tr><td>".repeat(DEPTH / 4),
                "</td></tr></table>".repeat(DEPTH / 4),
            );
            let (d, env) = parse(&html);
            let body = d.body.as_ref().unwrap();
            // The bold/italic run adds no elements, only the style.
            assert_eq!(dump(&body.children[0]), "\"deep\"");
            assert_eq!(env.fonts.borrow()[0], arial(14, 3));
            let depth = |mut e: &HTMLElement| {
                let mut n = 0;
                while let Some(c) =
                    e.children.iter().rev().find(|c| c.container && !matches!(c.data, ElementData::HangingIndent))
                {
                    e = c;
                    n += 1;
                }
                n
            };
            assert_eq!(depth(&body.children[1]), DEPTH - 1, "nested DIVs");
            assert_eq!(depth(&body.children[2]), 2 * DEPTH - 1, "nested UL/LI");
            assert_eq!(depth(&body.children[3]), 3 * (DEPTH / 4) - 1, "nested TABLE/TR/TD");
            assert_eq!(d.ul_count, i32::try_from(DEPTH).unwrap());
        })
        .unwrap()
        .join()
        .unwrap();
}

/// The deepest element tree under `e` (the element itself counts 1).
fn max_depth(e: &HTMLElement) -> usize {
    1 + e.children.iter().map(max_depth).max().unwrap_or(0)
}

/// A page of thousands of unclosed nested tags (a broken or hostile page) must not overflow the stack: the parser
/// follows at most `MAX_NESTING` element levels and drops deeper start tags, keeping their text.
#[test]
fn pathological_nesting_is_cut_off_instead_of_overflowing_the_stack() {
    use av_win::html_doc::parser::MAX_NESTING;
    std::thread::Builder::new()
        .stack_size(8 << 20)
        .spawn(|| {
            for open in [
                "<b>",
                "<div>",
                "<ul><li>",
                "<table><tr><td>",
                "<span>",
                "<a href=x>",
                "<blockquote>",
                "<font size=1>",
                "<dl><dd>",
                "<center>",
                "<form>",
                "<h1>",
                "<blink>",
                "<map><p>",
                "<p><em>",
            ] {
                let (d, _) = parse(&format!("<html><body>{}x</body></html>", open.repeat(20_000)));
                assert_eq!(d.nesting, 0, "{open}: the nesting count is balanced");
                let depth = max_depth(d.body.as_ref().unwrap());
                assert!(depth <= 3 * MAX_NESTING as usize, "{open}: tree depth {depth}");
                if matches!(open, "<b>" | "<div>" | "<center>" | "<font size=1>") {
                    assert!(segments(&d).iter().any(|s| s.text == b"x"), "{open}: the text is kept");
                }
            }
        })
        .unwrap()
        .join()
        .unwrap();
}

// ---------------------------------------------------------------------------
// The game's environment (`html_doc::env`)
// ---------------------------------------------------------------------------

mod game_env {
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;

    use av_win::draw::BufferInterface;
    use av_win::html::WinHTML;
    use av_win::html_doc::elements::{ElementData, HtmlEnv, obj};
    use av_win::html_doc::env::{GameHtmlEnv, load_image, set_image_loader, set_url_resolver};
    use av_win::testing::MemBuffer;
    use av_win::win::WinRef;
    use framework::math::Rect;

    /// Removes the installed loader and resolver when a test ends, also when it fails.
    struct Restore;
    impl Drop for Restore {
        fn drop(&mut self) {
            set_image_loader(None);
            set_url_resolver(None);
        }
    }

    fn env() -> GameHtmlEnv {
        GameHtmlEnv::new(Rc::new(RefCell::new(Vec::new())))
    }

    fn url(env: &GameHtmlEnv, href: &str, base: &str) -> String {
        String::from_utf8(env.full_url(href.as_bytes(), base.as_bytes())).unwrap()
    }

    /// The default resolution: a URL with a scheme (two or more characters, so `c:` is a drive) or no base stays
    /// as it is; a fragment replaces the base's fragment; anything else replaces what follows the base's last `/`.
    #[test]
    fn default_url_resolution() {
        let _r = Restore;
        set_url_resolver(None);
        let e = env();
        let base = "sc4://html/dir/index.htm";
        assert_eq!(url(&e, "page.htm", base), "sc4://html/dir/page.htm");
        assert_eq!(url(&e, "sub/x.htm", base), "sc4://html/dir/sub/x.htm");
        assert_eq!(url(&e, "../up.htm", base), "sc4://html/dir/../up.htm");
        assert_eq!(url(&e, "http://example.invalid/a", base), "http://example.invalid/a");
        assert_eq!(url(&e, "file:///tmp/a.htm", base), "file:///tmp/a.htm");
        assert_eq!(url(&e, "c:/x.htm", base), "sc4://html/dir/c:/x.htm");
        assert_eq!(url(&e, "a-b:c", base), "sc4://html/dir/a-b:c", "a scheme is alphanumeric");
        assert_eq!(url(&e, "#top", "sc4://h/p.htm#old"), "sc4://h/p.htm#top");
        assert_eq!(url(&e, "#top", base), "sc4://html/dir/index.htm#top");
        assert_eq!(url(&e, "page.htm", ""), "page.htm");
        assert_eq!(url(&e, "page.htm", "index.htm"), "page.htm");
        assert_eq!(url(&e, "", base), "sc4://html/dir/");
    }

    /// An installed resolver replaces the default until it is removed.
    #[test]
    fn installed_url_resolver_is_used() {
        let _r = Restore;
        set_url_resolver(Some(|href, base| [href, b"@", base].concat()));
        let e = env();
        assert_eq!(url(&e, "a", "b"), "a@b");
        set_url_resolver(None);
        assert_eq!(url(&e, "a", "b"), "a");
    }

    thread_local! {
        static LOADS: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    }

    fn loader(url: &[u8]) -> Option<Rc<dyn BufferInterface>> {
        LOADS.with(|l| l.borrow_mut().push(String::from_utf8_lossy(url).into_owned()));
        if url.ends_with(b"missing.png") {
            return None;
        }
        Some(MemBuffer::new(6, 3))
    }

    /// Images load through the installed loader; network schemes (any case) never reach it.
    #[test]
    fn image_loading_skips_network_schemes() {
        let _r = Restore;
        LOADS.with(|l| l.borrow_mut().clear());
        set_image_loader(None);
        assert!(load_image(b"sc4://img/a.png").is_none(), "no loader");
        set_image_loader(Some(loader));
        assert_eq!(load_image(b"sc4://img/a.png").map(|b| (b.width(), b.height())), Some((6, 3)));
        assert!(load_image(b"sc4://img/missing.png").is_none());
        for net in ["http://x/a.png", "HTTPS://x/a.png", "ftp://x/a.png", "Ftp:a"] {
            assert!(load_image(net.as_bytes()).is_none(), "{net}");
        }
        assert_eq!(LOADS.with(|l| l.borrow().clone()), ["sc4://img/a.png", "sc4://img/missing.png"]);
    }

    /// The window's base URL is shared with the documents it owns; image requests are recorded in order.
    #[test]
    fn base_url_and_image_requests_are_recorded() {
        let shared = Rc::new(RefCell::new(b"old".to_vec()));
        let e = GameHtmlEnv::new(shared.clone());
        e.window_base_url(b"sc4://new/base.htm");
        assert_eq!(*shared.borrow(), b"sc4://new/base.htm");
        e.request_image(3, b"a.png");
        e.request_image(1, b"b.png");
        assert_eq!(*e.requests.borrow(), [(3, b"a.png".to_vec()), (1, b"b.png".to_vec())]);
        assert!(!e.is_visited(b"anything"));
    }

    /// Without graphics or font services the colours are 0 and there are no fonts or bullets.
    #[test]
    fn without_services_nothing_is_created() {
        av_win::services::clear_all();
        let e = env();
        assert_eq!(e.rgb_to_native(10, 20, 30), 0);
        assert!(e.font_acquire(b"arial", 0, 12, 0, true).is_none());
        assert!(e.create_bullet_buffer(0, 6, 0xFF, None).is_none());
    }

    /// With the graphics service, colours convert through it and a bullet is a (size + 4) x (size + 2) buffer
    /// filled with the background (grey by default), with a circle in the bullet colour for style 0 only.
    #[test]
    fn bullets_are_drawn_through_the_graphics_service() {
        let (_wm, _gs) = av_win::testing::setup(64, 64);
        let e = env();
        assert_eq!(e.rgb_to_native(0x12, 0x34, 0x56), 0x12_3456);
        let ink = 0x00_FF_00u32;
        let b = e.create_bullet_buffer(0, 8, ink, Some((1, 2, 3))).unwrap();
        assert_eq!((b.width(), b.height()), (12, 10));
        let px = |x, y| b.get_pixel(x, y) & 0xFF_FFFF;
        assert_eq!(px(11, 9), 0x01_0203, "the corner keeps the background");
        let inked = (0..10).flat_map(|y| (0..12).map(move |x| (x, y))).filter(|&(x, y)| px(x, y) == ink).count();
        assert!(inked > 8, "the circle was drawn ({inked} pixels)");
        assert!(!b.is_locked(), "every lock was released");
        let plain = e.create_bullet_buffer(1, 8, ink, None).unwrap();
        let grey = (0..10)
            .flat_map(|y| (0..12).map(move |x| (x, y)))
            .all(|(x, y)| plain.get_pixel(x, y) & 0xFF_FFFF == 0xC0_C0C0);
        assert!(grey, "style 1 is only the default grey background");
        av_win::services::clear_all();
    }

    /// The default stretch copies the source rectangle into the destination with a plain blit.
    #[test]
    fn stretch_falls_back_to_a_plain_blit() {
        let e = env();
        let src: Rc<dyn BufferInterface> = MemBuffer::new(2, 2);
        src.fill_all(0x00_AB_CD_EF, None);
        let dst: Rc<dyn BufferInterface> = MemBuffer::new(4, 4);
        assert!(e.blt_stretch(&dst, &src, &Rect::new(0, 0, 2, 2), &Rect::new(1, 1, 3, 3), None));
        assert_eq!(dst.get_pixel(1, 1) & 0xFF_FFFF, 0xAB_CDEF);
        assert_eq!(dst.get_pixel(0, 0) & 0xFF_FFFF, 0);
    }

    /// Setting a document on the HTML window loads the requested images through the installed loader: an IMG gets
    /// the bitmap and its size, the BODY its background; a missing image leaves the element without a bitmap.
    #[test]
    fn window_document_loads_images_through_the_loader() {
        let _r = Restore;
        LOADS.with(|l| l.borrow_mut().clear());
        set_url_resolver(None);
        set_image_loader(Some(loader));
        let h = WinHTML::new();
        let w: WinRef = h.clone();
        assert!(w.init());
        let html = b"<html><body background=bg.png><img src=a.png><img src=missing.png width=5><img src=http://x/n.png></body></html>";
        assert!(h.set_document(html, "sc4://html/dir/page.htm"));
        assert_eq!(h.get_load_status(), 2);
        assert_eq!(
            LOADS.with(|l| l.borrow().clone()),
            ["sc4://html/dir/bg.png", "sc4://html/dir/a.png", "sc4://html/dir/missing.png"]
        );
        let doc = h.doc().unwrap();
        let doc = doc.borrow();
        let body = doc.body.as_ref().unwrap();
        assert!(matches!(body.data, ElementData::Body { bitmap: Some(_), .. }));
        let imgs: Vec<_> = body.children.iter().filter(|c| c.obj_type == obj::IMG).collect();
        assert!(matches!(imgs[0].data, ElementData::Img { bitmap: Some(_), width: 6, height: 3, .. }));
        assert!(matches!(imgs[1].data, ElementData::Img { bitmap: None, width: 5, .. }));
        assert!(matches!(imgs[2].data, ElementData::Img { bitmap: None, .. }));
        let n = Cell::new(0);
        body.walk(&mut |_| n.set(n.get() + 1));
        assert_eq!(n.get(), 4);
    }
}
