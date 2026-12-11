//! Static checks of the markup a mod ships: HTML templates, SVG pictures, XML files and style sheets.
//!
//! The mod UI renders HTML and CSS without a script engine, so these checks refuse whatever would run code,
//! pull content from outside the package, or exploit a renderer: script elements and handlers, script and
//! document `data:` URLs, remote loads, CSS imports and legacy CSS code hooks, SVG elements that embed other
//! documents, and XML entity tricks. HTML goes through the same parser a browser uses (`html5ever`), so entity
//! encodings and odd casing are decoded exactly as a renderer would decode them; CSS goes through the CSS
//! tokenizer (`cssparser`), so escapes such as `\75\72\6c(` are seen as `url(`.

use std::borrow::Cow;
use std::cell::{Cell, OnceCell, RefCell};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::rc::Rc;

use cssparser::{Parser, Token};
use html5ever::tendril::{StrTendril, TendrilSink};
use html5ever::tree_builder::{ElementFlags, NodeOrText, QuirksMode, TreeBuilderOpts, TreeSink};
use html5ever::{Attribute, LocalName, Namespace, ParseOpts, QualName};
use memchr::memmem;
use roxmltree::{Document, Node, NodeType, ParsingOptions};

use crate::Limits;
use crate::manifest::escape;
use crate::report::{Findings, Severity};

/// The kind of markup a file holds, decided from its extension.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MarkupKind {
    Html,
    Svg,
    Css,
    /// SCSS, Sass or Less source: tokenized as CSS, and local `@import`s are allowed.
    Scss,
    Xml,
}

/// The findings one file may record before the rest are summed up in one `T099`.
const MAX_FILE_FINDINGS: usize = 100;
/// The CSS block nesting the scan follows; deeper input is refused rather than skipped.
const MAX_CSS_DEPTH: usize = 64;
/// Conditional comments and style text are parsed as HTML again, to this depth.
const MAX_REPARSE_DEPTH: usize = 2;
/// The nodes an XML document may have.
const MAX_XML_NODES: u32 = 1_000_000;
/// The nodes an SVG may expand to once every `<use>` is replaced by what it points at.
const MAX_USE_EXPANSION: u64 = 1_000_000;
/// How deep chains of `<use>` pointing at elements holding other `<use>` may go.
const MAX_USE_DEPTH: usize = 64;
/// The node visits the `<use>` expansion estimate may spend.
const MAX_USE_WORK: u64 = 4_000_000;
/// Entity declarations a DTD may hold.
const MAX_ENTITIES: usize = 64;
/// The bytes the entity references of one document may expand to.
const MAX_ENTITY_EXPANSION: usize = 1 << 20;
/// How deep HTML elements may nest: browsers stop nesting there too. The HTML parser's work grows with the
/// square of the elements left open, so deeper input is refused rather than parsed.
const MAX_HTML_DEPTH: usize = 512;
/// HTML is fed to the parser in pieces of this many bytes, so input nested too deep stops early.
const HTML_CHUNK: usize = 4096;

const XHTML_NS: &str = "http://www.w3.org/1999/xhtml";
const SVG_NS: &str = "http://www.w3.org/2000/svg";
const MATHML_NS: &str = "http://www.w3.org/1998/Math/MathML";
const XSLT_NS: &str = "http://www.w3.org/1999/XSL/Transform";
const XLINK_NS: &str = "http://www.w3.org/1999/xlink";
const XML_EVENTS_NS: &str = "http://www.w3.org/2001/xml-events";
const XML_NS: &str = "http://www.w3.org/XML/1998/namespace";

/// Scans one markup file.
pub(crate) fn scan(path: &str, bytes: &[u8], kind: MarkupKind, limits: &Limits, findings: &mut Findings) {
    let mut out = Out::new(path, findings);
    if bytes.len() > limits.max_text_bytes {
        out.add(
            "T000",
            Severity::Reject,
            format!("{} bytes of markup, over the {} a text file may have", bytes.len(), limits.max_text_bytes),
        );
    } else {
        let text = decode(bytes, &mut out);
        match kind {
            MarkupKind::Html => scan_html(&text, &mut out, 0),
            MarkupKind::Svg | MarkupKind::Xml => scan_xml(&text, kind, &mut out),
            MarkupKind::Css => scan_css(&text, CssMode::Stylesheet, &mut out),
            MarkupKind::Scss => scan_css(&text, CssMode::Preprocessor, &mut out),
        }
    }
    out.finish();
}

/// Collects one file's findings: identical ones are recorded once, and past [`MAX_FILE_FINDINGS`] only their
/// count and highest severity are kept.
struct Out<'a> {
    path: &'a str,
    /// How many folders deep the file is, to tell when a relative URL climbs out of the package.
    depth: usize,
    findings: &'a mut Findings,
    seen: BTreeSet<(&'static str, String)>,
    dropped: usize,
    worst_dropped: Option<Severity>,
}

impl<'a> Out<'a> {
    fn new(path: &'a str, findings: &'a mut Findings) -> Self {
        Out { path, depth: path.matches('/').count(), findings, seen: BTreeSet::new(), dropped: 0, worst_dropped: None }
    }

    fn add(&mut self, code: &'static str, severity: Severity, message: String) {
        if self.seen.contains(&(code, message.clone())) {
            return;
        }
        if self.seen.len() < MAX_FILE_FINDINGS {
            self.findings.add(code, severity, self.path, message.clone());
            self.seen.insert((code, message));
        } else {
            self.dropped += 1;
            self.worst_dropped = Some(self.worst_dropped.map_or(severity, |worst| worst.max(severity)));
        }
    }

    fn finish(self) {
        if let Some(worst) = self.worst_dropped {
            self.findings.add(
                "T099",
                worst,
                self.path,
                format!("{} more markup findings in this file were not recorded", self.dropped),
            );
        }
    }
}

/// Turns the bytes into text the way a renderer would, noting the encodings used to hide content.
fn decode<'b>(bytes: &'b [u8], out: &mut Out) -> Cow<'b, str> {
    let text = if bytes.starts_with(b"\xFF\xFE") || bytes.starts_with(b"\xFE\xFF") {
        out.add(
            "T013",
            Severity::Review,
            "UTF-16 text: the mod UI reads UTF-8, so this encoding only hides the content from simple filters"
                .to_owned(),
        );
        let big_endian = bytes[0] == 0xFE;
        let units = bytes[2..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&pair| if big_endian { u16::from_be_bytes(pair) } else { u16::from_le_bytes(pair) });
        Cow::Owned(char::decode_utf16(units).map(|unit| unit.unwrap_or(char::REPLACEMENT_CHARACTER)).collect())
    } else {
        let text = String::from_utf8_lossy(bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes));
        if matches!(text, Cow::Owned(_)) {
            out.add("T014", Severity::Warn, "not valid UTF-8: the invalid bytes were scanned as U+FFFD".to_owned());
        }
        text
    };
    if text.contains('\0') {
        out.add(
            "T015",
            Severity::Warn,
            "NUL characters in text: they were removed for the scan, as some renderers drop them".to_owned(),
        );
        return Cow::Owned(text.replace('\0', ""));
    }
    text
}

// --- HTML ---------------------------------------------------------------------------------------------------

/// Parses HTML the way a browser does and checks every element it creates. Input that holds `noscript` is
/// parsed a second time with scripting off, since the two modes build different elements from it. Conditional
/// comments and style text that holds markup are parsed again as HTML, `reparse_depth` levels deep: a tree that
/// is serialized and parsed again can turn style text into elements.
fn scan_html(text: &str, out: &mut Out, reparse_depth: usize) {
    let lowered = text.to_ascii_lowercase();
    let mut modes = vec![true];
    if memmem::find(lowered.as_bytes(), b"noscript").is_some() {
        modes.push(false);
    }
    for scripting_enabled in modes {
        let opts = ParseOpts {
            tree_builder: TreeBuilderOpts { scripting_enabled, ..TreeBuilderOpts::default() },
            ..ParseOpts::default()
        };
        let too_deep = Rc::new(Cell::new(false));
        let mut parser = html5ever::parse_document(HtmlSink::new(Rc::clone(&too_deep)), opts);
        let mut rest = text;
        while !rest.is_empty() && !too_deep.get() {
            let mut cut = HTML_CHUNK.min(rest.len());
            while !rest.is_char_boundary(cut) {
                cut -= 1;
            }
            let (piece, tail) = rest.split_at(cut);
            parser.process(StrTendril::from_slice(piece));
            rest = tail;
        }
        let parsed = parser.finish();
        if too_deep.get() {
            out.add(
                "T035",
                Severity::Reject,
                format!("HTML elements nested more than {MAX_HTML_DEPTH} deep: the rest of the file was not parsed"),
            );
        }
        for (name, attrs) in &parsed.elements {
            let space = Space::of(&name.ns, false);
            let attrs: Vec<Attr> = attrs
                .iter()
                .map(|attr| Attr { space: AttrSpace::of(&attr.name.ns), name: &attr.name.local, value: &attr.value })
                .collect();
            check_element(space, &name.local.to_ascii_lowercase(), &attrs, out);
        }
        for style in &parsed.styles {
            let css = style.text.borrow();
            scan_css(&css, CssMode::Stylesheet, out);
            if reparse_depth < MAX_REPARSE_DEPTH && css.contains('<') {
                scan_html(&css, out, reparse_depth + 1);
            }
        }
        if reparse_depth < MAX_REPARSE_DEPTH {
            for comment in &parsed.conditional_comments {
                scan_html(comment, out, reparse_depth + 1);
            }
        }
    }
}

/// An element the HTML parser created. Only the name, the depth, the template contents and, for style
/// elements, the text are kept: the checks look at elements one by one, not at the tree.
struct HtmlNode {
    name: QualName,
    /// How many elements enclose this one, counted when the parser places it.
    depth: Cell<usize>,
    collects_text: bool,
    annotation_xml_integration_point: bool,
    template_contents: OnceCell<Rc<HtmlNode>>,
    text: RefCell<String>,
}

impl HtmlNode {
    /// A node the checks never look at: the document, comments, template contents.
    fn placeholder() -> Rc<Self> {
        HtmlNode::new(QualName::new(None, Namespace::from(""), LocalName::from("")), false)
    }

    fn new(name: QualName, annotation_xml_integration_point: bool) -> Rc<Self> {
        let collects_text = &*name.local == "style" && matches!(&*name.ns, XHTML_NS | SVG_NS);
        Rc::new(HtmlNode {
            name,
            depth: Cell::new(0),
            collects_text,
            annotation_xml_integration_point,
            template_contents: OnceCell::new(),
            text: RefCell::new(String::new()),
        })
    }
}

/// What the HTML parser built, as the checks need it.
struct Parsed {
    elements: Vec<(QualName, Vec<Attribute>)>,
    styles: Vec<Rc<HtmlNode>>,
    conditional_comments: Vec<String>,
}

/// A tree sink that records elements, style text and conditional comments instead of building a tree.
struct HtmlSink {
    document: Rc<HtmlNode>,
    elements: RefCell<Vec<(QualName, Vec<Attribute>)>>,
    styles: RefCell<Vec<Rc<HtmlNode>>>,
    conditional_comments: RefCell<Vec<String>>,
    /// Set once an element is placed deeper than [`MAX_HTML_DEPTH`]; the caller then stops feeding the parser.
    too_deep: Rc<Cell<bool>>,
}

impl HtmlSink {
    fn new(too_deep: Rc<Cell<bool>>) -> Self {
        HtmlSink {
            document: HtmlNode::placeholder(),
            elements: RefCell::default(),
            styles: RefCell::default(),
            conditional_comments: RefCell::default(),
            too_deep,
        }
    }

    /// Records the depth of a node the parser places, noting input nested past [`MAX_HTML_DEPTH`].
    fn place(&self, child: &NodeOrText<Rc<HtmlNode>>, depth: usize) {
        if let NodeOrText::AppendNode(node) = child {
            node.depth.set(depth);
            if depth > MAX_HTML_DEPTH {
                self.too_deep.set(true);
            }
        }
    }

    fn append_text(parent: &HtmlNode, child: &NodeOrText<Rc<HtmlNode>>) {
        if let NodeOrText::AppendText(text) = child
            && parent.collects_text
        {
            parent.text.borrow_mut().push_str(text);
        }
    }
}

impl TreeSink for HtmlSink {
    type Handle = Rc<HtmlNode>;
    type Output = Parsed;
    type ElemName<'a> = &'a QualName;

    fn finish(self) -> Parsed {
        Parsed {
            elements: self.elements.into_inner(),
            styles: self.styles.into_inner(),
            conditional_comments: self.conditional_comments.into_inner(),
        }
    }

    fn parse_error(&self, _message: Cow<'static, str>) {}

    fn get_document(&self) -> Rc<HtmlNode> {
        Rc::clone(&self.document)
    }

    fn elem_name<'a>(&'a self, target: &'a Rc<HtmlNode>) -> &'a QualName {
        &target.name
    }

    fn create_element(&self, name: QualName, attrs: Vec<Attribute>, flags: ElementFlags) -> Rc<HtmlNode> {
        let node = HtmlNode::new(name.clone(), flags.mathml_annotation_xml_integration_point);
        if node.collects_text {
            self.styles.borrow_mut().push(Rc::clone(&node));
        }
        self.elements.borrow_mut().push((name, attrs));
        node
    }

    fn create_comment(&self, text: StrTendril) -> Rc<HtmlNode> {
        if text.trim_start().get(..3).is_some_and(|start| start.eq_ignore_ascii_case("[if")) {
            self.conditional_comments.borrow_mut().push(text.to_string());
        }
        HtmlNode::placeholder()
    }

    fn create_pi(&self, _target: StrTendril, _data: StrTendril) -> Rc<HtmlNode> {
        HtmlNode::placeholder()
    }

    fn append(&self, parent: &Rc<HtmlNode>, child: NodeOrText<Rc<HtmlNode>>) {
        self.place(&child, parent.depth.get() + 1);
        Self::append_text(parent, &child);
    }

    fn append_based_on_parent_node(
        &self,
        element: &Rc<HtmlNode>,
        prev_element: &Rc<HtmlNode>,
        child: NodeOrText<Rc<HtmlNode>>,
    ) {
        // The node lands beside `element` or inside `prev_element`: count the deeper of the two.
        self.place(&child, element.depth.get().max(prev_element.depth.get() + 1));
        Self::append_text(prev_element, &child);
    }

    fn append_doctype_to_document(&self, _name: StrTendril, _public_id: StrTendril, _system_id: StrTendril) {}

    fn get_template_contents(&self, target: &Rc<HtmlNode>) -> Rc<HtmlNode> {
        // The contents sit at the template's depth, so nested templates cannot reset the count.
        Rc::clone(target.template_contents.get_or_init(|| {
            let contents = HtmlNode::placeholder();
            contents.depth.set(target.depth.get());
            contents
        }))
    }

    fn same_node(&self, x: &Rc<HtmlNode>, y: &Rc<HtmlNode>) -> bool {
        Rc::ptr_eq(x, y)
    }

    fn set_quirks_mode(&self, _mode: QuirksMode) {}

    fn append_before_sibling(&self, sibling: &Rc<HtmlNode>, new_node: NodeOrText<Rc<HtmlNode>>) {
        self.place(&new_node, sibling.depth.get());
    }

    fn add_attrs_if_missing(&self, target: &Rc<HtmlNode>, attrs: Vec<Attribute>) {
        // The attributes of a second `<html>` or `<body>` land on the first one: check them like any other.
        self.elements.borrow_mut().push((target.name.clone(), attrs));
    }

    fn remove_from_parent(&self, _target: &Rc<HtmlNode>) {}

    fn reparent_children(&self, _node: &Rc<HtmlNode>, _new_parent: &Rc<HtmlNode>) {}

    fn is_mathml_annotation_xml_integration_point(&self, handle: &Rc<HtmlNode>) -> bool {
        handle.annotation_xml_integration_point
    }
}

// --- Elements and attributes, shared by the HTML and XML paths ----------------------------------------------

/// The vocabulary an element belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Space {
    Html,
    Svg,
    MathMl,
    Xslt,
    XmlEvents,
    /// Plain XML data: none of the element rules apply.
    Other,
}

impl Space {
    fn of(namespace: &str, svg_default: bool) -> Space {
        match namespace {
            XHTML_NS => Space::Html,
            SVG_NS => Space::Svg,
            MATHML_NS => Space::MathMl,
            XSLT_NS => Space::Xslt,
            XML_EVENTS_NS => Space::XmlEvents,
            "" if svg_default => Space::Svg,
            _ => Space::Other,
        }
    }
}

/// The namespace of an attribute, as far as the rules care.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AttrSpace {
    None,
    XLink,
    Xml,
    XmlEvents,
    Other,
}

impl AttrSpace {
    fn of(namespace: &str) -> AttrSpace {
        match namespace {
            "" => AttrSpace::None,
            XLINK_NS => AttrSpace::XLink,
            XML_NS => AttrSpace::Xml,
            XML_EVENTS_NS => AttrSpace::XmlEvents,
            _ => AttrSpace::Other,
        }
    }
}

struct Attr<'a> {
    space: AttrSpace,
    name: &'a str,
    value: &'a str,
}

/// How a URL is used, which decides what it may point at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum UrlUse {
    /// A link the player may follow.
    Navigate,
    /// A resource the renderer fetches by itself.
    Load,
    /// The target of an SVG `<use>`, which is rendered in place.
    Use,
    /// A `url()` or import in a style sheet.
    Css,
}

/// Elements that embed another document or a plugin.
const EMBEDDING_ELEMENTS: &[&str] =
    &["iframe", "frame", "frameset", "object", "embed", "applet", "portal", "fencedframe"];
/// SVG animation elements, which can rewrite another attribute while the picture plays.
const ANIMATION_ELEMENTS: &[&str] = &["animate", "set", "animatetransform", "animatemotion", "animatecolor"];
/// Attributes whose value is a URL the renderer loads.
const LOAD_ATTRIBUTES: &[&str] = &[
    "src",
    "data",
    "poster",
    "background",
    "lowsrc",
    "dynsrc",
    "codebase",
    "classid",
    "archive",
    "manifest",
    "icon",
    "profile",
    "action",
    "formaction",
];
/// Attributes whose value is a URL the player may follow.
const NAVIGATE_ATTRIBUTES: &[&str] = &["cite", "longdesc"];

fn check_element(space: Space, local: &str, attrs: &[Attr], out: &mut Out) {
    let element = escape(local);
    match space {
        Space::Html | Space::Svg | Space::MathMl if local == "script" => {
            out.add("T001", Severity::Reject, format!("a <{element}> element: mods cannot run scripts"));
        }
        Space::Svg if matches!(local, "handler" | "listener") => {
            out.add("T001", Severity::Reject, format!("an SVG <{element}> element runs script on events"));
        }
        Space::XmlEvents => {
            out.add("T001", Severity::Reject, format!("an XML Events <{element}> element attaches script to events"));
        }
        Space::Html if EMBEDDING_ELEMENTS.contains(&local) => {
            out.add("T002", Severity::Reject, format!("an <{element}> element embeds another document or a plugin"));
        }
        Space::Html if local == "form" => {
            out.add("T003", Severity::Reject, "a <form> element: mod UI cannot submit forms".to_owned());
        }
        Space::Html if local == "meta" => check_meta(attrs, out),
        Space::Html if local == "base" => {
            out.add("T005", Severity::Reject, "a <base> element changes where every relative URL points".to_owned());
        }
        Space::Html if local == "link" => {
            let rel = attribute(attrs, "rel").unwrap_or_default().to_ascii_lowercase();
            if rel.split_ascii_whitespace().any(|token| token == "import") {
                out.add("T006", Severity::Reject, "a <link rel=import> loads another document".to_owned());
            }
        }
        Space::Svg | Space::MathMl if local == "foreignobject" => {
            out.add(
                "T030",
                Severity::Reject,
                "an SVG <foreignObject> embeds HTML inside the picture, out of reach of the picture rules".to_owned(),
            );
        }
        Space::Svg if ANIMATION_ELEMENTS.contains(&local) => check_animation(attrs, out),
        Space::Xslt => {
            out.add(
                "T033",
                Severity::Review,
                format!("an XSLT <{element}> element: style sheets that transform documents can run code"),
            );
        }
        _ => {}
    }
    if space == Space::Other {
        return;
    }
    for attr in attrs {
        check_attribute(space, local, attr, out);
    }
}

fn attribute<'a>(attrs: &'a [Attr], name: &str) -> Option<&'a str> {
    attrs
        .iter()
        .find(|attr| attr.space == AttrSpace::None && attr.name.eq_ignore_ascii_case(name))
        .map(|attr| attr.value)
}

fn check_meta(attrs: &[Attr], out: &mut Out) {
    let content = attribute(attrs, "content").unwrap_or_default().to_ascii_lowercase();
    if let Some(equiv) = attribute(attrs, "http-equiv") {
        let equiv = equiv.trim().to_ascii_lowercase();
        if equiv == "content-type" && is_utf8_charset(&content) {
            return;
        }
        out.add(
            "T004",
            Severity::Reject,
            format!("a <meta http-equiv=\"{}\"> changes how the page loads or redirects it", escape(&equiv)),
        );
    }
    if let Some(charset) = attribute(attrs, "charset")
        && !is_utf8_charset(&charset.to_ascii_lowercase())
    {
        out.add(
            "T004",
            Severity::Review,
            format!("a <meta charset=\"{}\">: encodings other than UTF-8 can hide markup", escape(charset)),
        );
    }
}

fn is_utf8_charset(text: &str) -> bool {
    let text = text.trim();
    text.is_empty()
        || text == "utf-8"
        || text == "utf8"
        || text.ends_with("charset=utf-8")
        || text.ends_with("charset=utf8")
}

/// SVG animations that target a link or a handler turn a harmless attribute into a script URL at run time.
fn check_animation(attrs: &[Attr], out: &mut Out) {
    let Some(target) = attribute(attrs, "attributename") else { return };
    let target = target.trim().to_ascii_lowercase();
    let local = target.rsplit(':').next().unwrap_or_default();
    if local == "href" || local == "src" || local == "style" || is_event_handler(local) {
        out.add(
            "T031",
            Severity::Reject,
            format!(
                "an SVG animation rewrites the \"{}\" attribute: the classic way to inject a script URL",
                escape(&target)
            ),
        );
    }
}

/// Whether an attribute name is an event handler: `on` followed by letters only. Template bindings such as
/// `on:click` and a bare `on` are not handlers.
fn is_event_handler(name: &str) -> bool {
    name.len() > 2
        && name.get(..2).is_some_and(|start| start.eq_ignore_ascii_case("on"))
        && name.bytes().skip(2).all(|b| b.is_ascii_alphabetic())
}

fn check_attribute(space: Space, element: &str, attr: &Attr, out: &mut Out) {
    let name = attr.name.to_ascii_lowercase();
    match attr.space {
        AttrSpace::XmlEvents => {
            out.add(
                "T007",
                Severity::Reject,
                format!("an XML Events attribute \"ev:{}\" attaches script to events", escape(&name)),
            );
            return;
        }
        AttrSpace::Other => return,
        AttrSpace::Xml => {
            if name == "base" {
                check_url(UrlUse::Load, "T005", "xml:base", attr.value, out);
            }
            return;
        }
        AttrSpace::None | AttrSpace::XLink => {}
    }
    if attr.space == AttrSpace::None && is_event_handler(&name) {
        out.add(
            "T007",
            Severity::Reject,
            format!(
                "an event handler attribute \"{}\" on <{}>: mods cannot run scripts",
                escape(&name),
                escape(element)
            ),
        );
        return;
    }
    if name == "href" {
        let (usage, code) = match (space, element) {
            (Space::Html, "link") => (UrlUse::Load, "T006"),
            (Space::Svg, "use") => (UrlUse::Use, "T010"),
            // Links, and `href` on HTML elements that do not load it (template elements may carry one).
            (Space::Html, _) | (Space::Svg, "a") => (UrlUse::Navigate, "T011"),
            _ => (UrlUse::Load, "T010"),
        };
        check_url(usage, code, &name, attr.value, out);
        return;
    }
    if attr.space == AttrSpace::XLink {
        return;
    }
    match name.as_str() {
        "srcdoc" => out.add(
            "T002",
            Severity::Reject,
            format!("a \"srcdoc\" attribute on <{}> embeds a whole document", escape(element)),
        ),
        "style" => scan_css(attr.value, CssMode::Declarations, out),
        "srcset" | "imagesrcset" => {
            for candidate in attr.value.split(',') {
                let url = candidate.split_ascii_whitespace().next().unwrap_or_default();
                check_url(UrlUse::Load, "T010", &name, url, out);
            }
        }
        "ping" => {
            for url in attr.value.split_ascii_whitespace() {
                check_url(UrlUse::Load, "T010", &name, url, out);
            }
        }
        _ if LOAD_ATTRIBUTES.contains(&name.as_str()) => check_url(UrlUse::Load, "T010", &name, attr.value, out),
        _ if NAVIGATE_ATTRIBUTES.contains(&name.as_str()) => {
            check_url(UrlUse::Navigate, "T011", &name, attr.value, out);
        }
        // SVG presentation attributes such as `fill` and `filter` take `url()` values.
        _ if memmem::find(attr.value.to_ascii_lowercase().as_bytes(), b"url(").is_some() => {
            scan_css(attr.value, CssMode::Declarations, out);
        }
        _ => {}
    }
}

// --- URLs ---------------------------------------------------------------------------------------------------

/// Schemes that run script.
const SCRIPT_SCHEMES: &[&str] = &["javascript", "vbscript", "livescript", "mocha", "jscript", "ecmascript"];
/// Schemes of remote content.
const REMOTE_SCHEMES: &[&str] = &["http", "https", "ftp", "ws", "wss"];
/// `data:` font types still written with an `application/` media type.
const FONT_APPLICATION_TYPES: &[&str] = &[
    "application/font-woff",
    "application/font-woff2",
    "application/x-font-woff",
    "application/font-sfnt",
    "application/x-font-ttf",
    "application/x-font-truetype",
    "application/x-font-opentype",
    "application/font-ttf",
    "application/font-otf",
    "application/vnd.ms-fontobject",
];

/// Applies the URL policy. `code` is the rule a remote or out-of-package address breaks.
fn check_url(usage: UrlUse, code: &'static str, attribute: &str, raw: &str, out: &mut Out) {
    // Browsers drop ASCII whitespace and control characters from URLs before reading the scheme; invisible
    // characters are dropped too, so that hiding them inside a scheme cannot get it past the scan.
    let normalized: String = raw
        .chars()
        .filter(|c| !c.is_whitespace() && !c.is_control() && !crate::archive::INVISIBLE.contains(c))
        .collect::<String>()
        .to_ascii_lowercase()
        .replace('\\', "/");
    let shown = escape(raw.trim());
    let scheme = normalized.split_once(':').map(|(scheme, _)| scheme).filter(|scheme| {
        scheme.starts_with(|c: char| c.is_ascii_alphabetic())
            && scheme.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'+' || b == b'-' || b == b'.')
    });
    match scheme {
        Some(scheme) if SCRIPT_SCHEMES.contains(&scheme) => out.add(
            "T008",
            Severity::Reject,
            format!("{attribute} holds a {scheme}: URL, which runs script: \"{shown}\""),
        ),
        Some("data") => check_data_url(usage, attribute, &normalized["data:".len()..], &shown, out),
        Some("file") => {
            out.add(code, Severity::Reject, format!("{attribute} points at a file on the player's disk: \"{shown}\""));
        }
        Some("about") if matches!(normalized.as_str(), "about:blank" | "about:srcdoc") => {}
        Some(scheme) if REMOTE_SCHEMES.contains(&scheme) || scheme == "mailto" || scheme == "tel" => {
            remote(usage, code, attribute, &shown, out);
        }
        Some(scheme) if usage == UrlUse::Navigate => out.add(
            "T011",
            Severity::Review,
            format!(
                "{attribute} links to a \"{}:\" address: custom protocols can start programs on the player's computer",
                escape(scheme)
            ),
        ),
        Some(scheme) => out.add(
            code,
            Severity::Reject,
            format!("{attribute} loads from a \"{}:\" address, outside the package: \"{shown}\"", escape(scheme)),
        ),
        None if normalized.starts_with("//") => remote(usage, code, attribute, &shown, out),
        None if climbs_out(&normalized, out.depth) => {
            let severity = if usage == UrlUse::Navigate { Severity::Warn } else { Severity::Reject };
            out.add(code, severity, format!("{attribute} climbs out of the package: \"{shown}\""));
        }
        None => {}
    }
}

fn remote(usage: UrlUse, code: &'static str, attribute: &str, shown: &str, out: &mut Out) {
    if usage == UrlUse::Navigate {
        out.add("T011", Severity::Warn, format!("{attribute} links to an outside address: \"{shown}\""));
    } else {
        out.add(
            code,
            Severity::Reject,
            format!("{attribute} loads content from outside the package, which can track players or change later: \"{shown}\""),
        );
    }
}

/// `data:` URLs may only hold pictures, fonts and media. An SVG picture is fine where it is drawn as an
/// image, but not where it becomes a document (`<a>`) or is rendered in place (`<use>`).
fn check_data_url(usage: UrlUse, attribute: &str, rest: &str, shown: &str, out: &mut Out) {
    let media_type = rest.split([';', ',']).next().unwrap_or_default();
    let allowed = match media_type {
        "image/svg+xml" => matches!(usage, UrlUse::Load | UrlUse::Css),
        _ => {
            ["image/", "font/", "audio/", "video/"].iter().any(|prefix| media_type.starts_with(prefix))
                || FONT_APPLICATION_TYPES.contains(&media_type)
        }
    };
    if !allowed {
        let shown_type = if media_type.is_empty() { "text/plain" } else { media_type };
        out.add(
            "T009",
            Severity::Reject,
            format!(
                "{attribute} holds a data: URL of type \"{}\" here, which can carry a document or a script: \"{shown}\"",
                escape(shown_type)
            ),
        );
    }
}

/// Whether a relative URL's `..` segments climb above the package root, given how deep the file is.
fn climbs_out(url: &str, depth: usize) -> bool {
    let path = url.split(['?', '#']).next().unwrap_or_default();
    if path.starts_with('/') {
        return false;
    }
    let mut level = depth;
    let mut segments = path.split('/').peekable();
    while let Some(segment) = segments.next() {
        match segment {
            ".." | "%2e%2e" | ".%2e" | "%2e." => {
                if level == 0 {
                    return true;
                }
                level -= 1;
            }
            "" | "." => {}
            // The last segment is the file itself.
            _ if segments.peek().is_none() => {}
            _ => level += 1,
        }
    }
    false
}

// --- CSS ----------------------------------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CssMode {
    /// A style sheet: `@import` is refused.
    Stylesheet,
    /// SCSS, Sass or Less source: local imports are how these files are split, so only remote ones are refused.
    Preprocessor,
    /// The value of a `style` or presentation attribute.
    Declarations,
}

/// Functions whose quoted strings are URLs.
const URL_FUNCTIONS: &[&str] =
    &["url", "src", "image", "image-set", "-webkit-image-set", "-moz-image-set", "cross-fade", "-webkit-cross-fade"];
/// Properties that bind code to elements in old browsers.
const CODE_PROPERTIES: &[&str] = &["-moz-binding", "behavior", "-ms-behavior"];

fn scan_css(text: &str, mode: CssMode, out: &mut Out) {
    let mut parser = Parser::new(text);
    let mut walker = CssWalker { mode, out, too_deep: false };
    walker.walk(&mut parser, 0, false);
}

struct CssWalker<'o, 'a> {
    mode: CssMode,
    out: &'o mut Out<'a>,
    too_deep: bool,
}

impl CssWalker<'_, '_> {
    /// Walks the tokens of one block, then of every block nested in it.
    fn walk(&mut self, parser: &mut Parser, depth: usize, in_url_function: bool) {
        // The names of identifiers split only by comments, glued back together: old renderers read
        // `expr/**/ession(` as `expression(`.
        let mut glued = String::new();
        let mut property: Option<String> = None;
        let mut import_pending = false;
        while let Ok(token) = parser.next_including_whitespace_and_comments() {
            let token = token.clone();
            match &token {
                Token::Comment(_) => continue,
                Token::WhiteSpace(_) => {
                    glued.clear();
                    continue;
                }
                Token::Ident(name) => {
                    glued.push_str(&name.to_ascii_lowercase());
                    property = Some(name.to_ascii_lowercase());
                    continue;
                }
                Token::Colon => {
                    if let Some(name) = property.take()
                        && CODE_PROPERTIES.contains(&name.as_str())
                    {
                        self.out.add(
                            "T023",
                            Severity::Reject,
                            format!("the CSS property \"{}\" binds code to elements", escape(&name)),
                        );
                    }
                }
                Token::AtKeyword(name) => {
                    let name = name.to_ascii_lowercase();
                    if matches!(name.as_str(), "import" | "use" | "forward") {
                        if self.mode == CssMode::Preprocessor {
                            import_pending = true;
                        } else if name == "import" {
                            self.out.add(
                                "T020",
                                Severity::Reject,
                                "a CSS @import pulls in another style sheet outside of the scan".to_owned(),
                            );
                        }
                    }
                }
                Token::UnquotedUrl(url) => self.url(url, import_pending),
                Token::QuotedString(text) if in_url_function || import_pending => self.url(text, import_pending),
                Token::Function(name) => {
                    let name = name.to_ascii_lowercase();
                    glued.push_str(&name);
                    if name == "expression" || glued.ends_with("expression") {
                        self.out.add(
                            "T022",
                            Severity::Reject,
                            "a CSS expression() runs script inside a style value".to_owned(),
                        );
                    }
                    let url_function = URL_FUNCTIONS.contains(&name.as_str());
                    self.nested(parser, depth, url_function, import_pending);
                }
                Token::ParenthesisBlock | Token::SquareBracketBlock | Token::CurlyBracketBlock => {
                    self.nested(parser, depth, false, false);
                }
                _ => {}
            }
            glued.clear();
            if !matches!(token, Token::Colon) {
                property = None;
            }
            if matches!(token, Token::Semicolon | Token::CurlyBracketBlock) {
                import_pending = false;
            }
        }
    }

    fn nested(&mut self, parser: &mut Parser, depth: usize, url_function: bool, import_pending: bool) {
        if depth + 1 >= MAX_CSS_DEPTH {
            if !self.too_deep {
                self.too_deep = true;
                self.out.add(
                    "T024",
                    Severity::Reject,
                    format!("CSS blocks nested more than {MAX_CSS_DEPTH} deep, past what the scan follows"),
                );
            }
            return;
        }
        // The walker never fails: errors only come from the block nesting limit, which is above ours.
        let _ = parser.parse_nested_block(|nested| {
            self.walk(nested, depth + 1, url_function || import_pending);
            Ok::<(), cssparser::ParseError<()>>(())
        });
    }

    fn url(&mut self, url: &str, import: bool) {
        let (usage, code) = if import { (UrlUse::Load, "T020") } else { (UrlUse::Css, "T021") };
        let label = if import { "an @import" } else { "a CSS url()" };
        check_url(usage, code, label, url, self.out);
    }
}

// --- SVG and XML --------------------------------------------------------------------------------------------

fn scan_xml(text: &str, kind: MarkupKind, out: &mut Out) {
    if !check_dtd(text, out) {
        return;
    }
    let options = ParsingOptions { allow_dtd: true, nodes_limit: MAX_XML_NODES, ..ParsingOptions::default() };
    let document = match Document::parse_with_options(text, options) {
        Ok(document) => document,
        Err(roxmltree::Error::NodesLimitReached) => {
            out.add("T035", Severity::Reject, format!("more than {MAX_XML_NODES} XML nodes"));
            return;
        }
        Err(roxmltree::Error::EntityReferenceLoop(_)) => {
            out.add("T032", Severity::Reject, "XML entities that refer to each other in a loop".to_owned());
            return;
        }
        Err(error) => {
            // Renderers are lenient with broken SVG inside HTML: read it the way the HTML parser would.
            out.add(
                "T034",
                Severity::Warn,
                format!("not well-formed XML ({}): scanned as HTML instead", escape(&error.to_string())),
            );
            scan_html(text, out, 0);
            return;
        }
    };
    let svg_default = kind == MarkupKind::Svg;
    for node in document.descendants() {
        match node.node_type() {
            NodeType::Element => {
                let space = Space::of(node.tag_name().namespace().unwrap_or_default(), svg_default);
                let local = node.tag_name().name().to_ascii_lowercase();
                let attrs: Vec<Attr> = node
                    .attributes()
                    .map(|attr| Attr {
                        space: AttrSpace::of(attr.namespace().unwrap_or_default()),
                        name: attr.name(),
                        value: attr.value(),
                    })
                    .collect();
                check_element(space, &local, &attrs, out);
                if local == "style" && matches!(space, Space::Svg | Space::Html) {
                    let css: String = node.children().filter(Node::is_text).filter_map(|child| child.text()).collect();
                    scan_css(&css, CssMode::Stylesheet, out);
                }
            }
            NodeType::PI => {
                if let Some(pi) = node.pi()
                    && pi.target.eq_ignore_ascii_case("xml-stylesheet")
                {
                    check_xml_stylesheet(pi.value.unwrap_or_default(), out);
                }
            }
            _ => {}
        }
    }
    if svg_default && let Err(message) = use_expansion(&document) {
        out.add("T035", Severity::Reject, message);
    }
}

/// Refuses the DTD features behind XML attacks: external entities, which read files or reach the network;
/// entities built from other entities, which expand exponentially; and plain entities referenced so often that
/// the document expands far past its size. The internal subset is read the way the XML parser reads it, so a
/// `>` inside a quoted value cannot end a declaration early. Plain entities, which drawing programs write for
/// namespace names, pass. Returns whether parsing may go on.
fn check_dtd(text: &str, out: &mut Out) -> bool {
    let (count, entities) = match internal_entities(text) {
        Ok(found) => found,
        Err(message) => {
            out.add("T032", Severity::Reject, message.to_owned());
            return false;
        }
    };
    if count > MAX_ENTITIES {
        out.add("T032", Severity::Reject, format!("{count} XML entity declarations, over the {MAX_ENTITIES} allowed"));
        return false;
    }
    let expansion = entity_expansion(text, &entities);
    if expansion > MAX_ENTITY_EXPANSION {
        out.add(
            "T032",
            Severity::Reject,
            format!("XML entity references expand to {expansion} bytes, over the {MAX_ENTITY_EXPANSION} allowed"),
        );
        return false;
    }
    true
}

const EXTERNAL_ENTITY: &str = "an external XML entity, which reads files or reaches the network";
const NESTED_ENTITY: &str = "XML entities built from other entities, the pattern of entity-expansion bombs";

fn is_xml_space(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\r' | '\n')
}

/// Skips a comment or a processing instruction at the start of `text`, if there is one.
fn skip_comment_or_pi(text: &str) -> Option<&str> {
    if let Some(after) = text.strip_prefix("<!--") {
        Some(after.split_once("-->").map_or("", |(_, tail)| tail))
    } else {
        text.strip_prefix("<?").map(|after| after.split_once("?>").map_or("", |(_, tail)| tail))
    }
}

/// The offset of the first character matching `stop` outside a quoted literal.
fn outside_quotes(text: &str, stop: impl Fn(char) -> bool) -> Option<usize> {
    let mut quote = None;
    for (at, c) in text.char_indices() {
        match quote {
            Some(open) => {
                if c == open {
                    quote = None;
                }
            }
            None if c == '"' || c == '\'' => quote = Some(c),
            None if stop(c) => return Some(at),
            None => {}
        }
    }
    None
}

/// The entity declarations of the internal DTD subset, read the way the XML parser reads the prolog: their
/// count, and the general entities with the length of their values. An `Err` names a feature that is refused.
fn internal_entities(text: &str) -> Result<(usize, HashMap<&str, usize>), &'static str> {
    let mut entities = HashMap::new();
    let mut count = 0;
    let mut rest = text.strip_prefix('\u{FEFF}').unwrap_or(text);
    // The XML declaration, comments, processing instructions and white space may come before the DOCTYPE.
    loop {
        rest = rest.trim_start_matches(is_xml_space);
        match skip_comment_or_pi(rest) {
            Some(tail) => rest = tail,
            None => break,
        }
    }
    let Some(doctype) = rest.strip_prefix("<!DOCTYPE") else { return Ok((count, entities)) };
    // The name and external identifier come first; their quoted literals may hold `[` or `>`.
    let Some(open) = outside_quotes(doctype, |c| c == '[' || c == '>') else { return Ok((count, entities)) };
    if doctype[open..].starts_with('>') {
        return Ok((count, entities));
    }
    rest = &doctype[open + 1..];
    loop {
        rest = rest.trim_start_matches(is_xml_space);
        if let Some(after) = rest.strip_prefix("<!ENTITY") {
            count += 1;
            let end = outside_quotes(after, |c| c == '>').unwrap_or(after.len());
            if let Some((name, length)) = entity_declaration(&after[..end])? {
                let longest = entities.entry(name).or_insert(0);
                *longest = length.max(*longest);
            }
            rest = after.get(end + 1..).unwrap_or("");
        } else if let Some(tail) = skip_comment_or_pi(rest) {
            rest = tail;
        } else if ["<!ELEMENT", "<!ATTLIST", "<!NOTATION"].iter().any(|keyword| rest.starts_with(keyword)) {
            // The XML parser ends these at the first `>`, quoted or not.
            rest = rest.split_once('>').map_or("", |(_, tail)| tail);
        } else {
            // `]` closes the subset; anything else is an error the XML parser stops at too.
            return Ok((count, entities));
        }
    }
}

/// One `<!ENTITY ...>` declaration, without its keyword and closing `>`: the name and value length of a plain
/// general entity, `None` for a malformed one the XML parser refuses, or the reason it is refused here.
fn entity_declaration(declaration: &str) -> Result<Option<(&str, usize)>, &'static str> {
    let body = declaration.trim_start_matches(is_xml_space);
    if body.starts_with('%') {
        // Parameter entities only serve to build other declarations.
        return Err(if body.contains("SYSTEM") || body.contains("PUBLIC") { EXTERNAL_ENTITY } else { NESTED_ENTITY });
    }
    let name_end = body.find(is_xml_space).unwrap_or(body.len());
    let definition = body[name_end..].trim_start_matches(is_xml_space);
    if definition.starts_with("SYSTEM") || definition.starts_with("PUBLIC") {
        return Err(EXTERNAL_ENTITY);
    }
    let Some(quote) = definition.chars().next().filter(|&c| c == '"' || c == '\'') else { return Ok(None) };
    let value = &definition[1..];
    let Some(close) = value.find(quote) else { return Ok(None) };
    let value = &value[..close];
    if value.contains(['&', '%']) {
        return Err(NESTED_ENTITY);
    }
    Ok(Some((&body[..name_end], value.len())))
}

/// The bytes the references to these entities expand to across the document, in text and attribute values.
fn entity_expansion(text: &str, entities: &HashMap<&str, usize>) -> usize {
    if entities.is_empty() {
        return 0;
    }
    let bytes = text.as_bytes();
    let mut total = 0usize;
    for at in memchr::memchr_iter(b'&', bytes) {
        // A name ends at the first byte no name may hold, which bounds the work per `&` by the next `&`.
        let tail = &bytes[at + 1..];
        let end = tail
            .iter()
            .position(|&b| matches!(b, b';' | b'&' | b'<' | b'>' | b'"' | b'\'' | b' ' | b'\t' | b'\r' | b'\n'))
            .unwrap_or(tail.len());
        if tail.get(end) == Some(&b';')
            && let Some(length) = std::str::from_utf8(&tail[..end]).ok().and_then(|name| entities.get(name))
        {
            total = total.saturating_add(*length);
        }
    }
    total
}

/// An `<?xml-stylesheet?>` may only point at a local CSS file: XSLT transforms the document.
fn check_xml_stylesheet(value: &str, out: &mut Out) {
    let pseudo_attribute = |name: &str| {
        let start = value.find(&format!("{name}="))? + name.len() + 1;
        let quote = value[start..].chars().next()?;
        let inner = &value[start + quote.len_utf8()..];
        Some(inner[..inner.find(quote)?].to_owned())
    };
    let kind = pseudo_attribute("type").unwrap_or_default().to_ascii_lowercase();
    if kind.contains("xsl") {
        out.add("T033", Severity::Review, "an XSLT style sheet, which transforms the document".to_owned());
    }
    if let Some(href) = pseudo_attribute("href") {
        check_url(UrlUse::Load, "T032", "xml-stylesheet href", &href, out);
    }
}

/// Estimates how many nodes an SVG becomes once every `<use>` is drawn: nested `<use>` elements multiply.
fn use_expansion(document: &Document) -> Result<u64, String> {
    let mut ids = HashMap::new();
    for node in document.descendants().filter(Node::is_element) {
        if let Some(id) = node.attribute("id").or_else(|| node.attribute((XML_NS, "id"))) {
            ids.entry(id).or_insert(node);
        }
    }
    let mut state = UseState { ids, sizes: HashMap::new(), active: HashSet::new(), work: 0 };
    let total = state.size(document.root(), 0)?;
    if total > MAX_USE_EXPANSION {
        return Err(format!("its <use> elements expand to more than {MAX_USE_EXPANSION} nodes"));
    }
    Ok(total)
}

struct UseState<'a, 'input> {
    ids: HashMap<&'a str, Node<'a, 'input>>,
    sizes: HashMap<roxmltree::NodeId, u64>,
    active: HashSet<roxmltree::NodeId>,
    work: u64,
}

impl<'a, 'input> UseState<'a, 'input> {
    fn size(&mut self, node: Node<'a, 'input>, depth: usize) -> Result<u64, String> {
        if let Some(&size) = self.sizes.get(&node.id()) {
            return Ok(size);
        }
        if depth > MAX_USE_DEPTH {
            return Err(format!("chains of <use> deeper than {MAX_USE_DEPTH}"));
        }
        self.active.insert(node.id());
        let mut total = 0u64;
        for descendant in node.descendants() {
            self.work += 1;
            if self.work > MAX_USE_WORK {
                return Err("its <use> elements are too intricate to bound".to_owned());
            }
            total = total.saturating_add(1);
            if descendant.is_element() && descendant.tag_name().name().eq_ignore_ascii_case("use") {
                let href = descendant.attribute("href").or_else(|| descendant.attribute((XLINK_NS, "href")));
                let target =
                    href.and_then(|href| href.trim().strip_prefix('#')).and_then(|id| self.ids.get(id).copied());
                if let Some(target) = target {
                    if self.active.contains(&target.id()) {
                        return Err("a <use> refers to an element that contains it, an endless picture".to_owned());
                    }
                    total = total.saturating_add(self.size(target, depth + 1)?);
                }
            }
            if total > MAX_USE_EXPANSION {
                return Err(format!("its <use> elements expand to more than {MAX_USE_EXPANSION} nodes"));
            }
        }
        self.active.remove(&node.id());
        self.sizes.insert(node.id(), total);
        Ok(total)
    }
}

#[cfg(test)]
mod tests {
    use std::fmt::Write;

    use super::*;

    fn scan_text(path: &str, kind: MarkupKind, text: &str) -> Vec<(&'static str, Severity)> {
        let mut findings = Findings::default();
        scan(path, text.as_bytes(), kind, &Limits::default(), &mut findings);
        findings.into_vec().into_iter().map(|f| (f.code, f.severity)).collect()
    }

    fn codes(path: &str, kind: MarkupKind, text: &str) -> Vec<&'static str> {
        scan_text(path, kind, text).into_iter().map(|(code, _)| code).collect()
    }

    #[test]
    fn template_bindings_are_not_handlers() {
        let html = r#"<button class:on="x" on:click="call('a', 1)" on="1" data-mode="{{ m }}">x</button>"#;
        assert!(codes("t.html", MarkupKind::Html, html).is_empty());
        assert!(is_event_handler("onclick") && is_event_handler("ONLOAD"));
        assert!(!is_event_handler("on") && !is_event_handler("on:click") && !is_event_handler("on-off"));
    }

    #[test]
    fn script_urls_are_found_through_entities_and_whitespace() {
        for href in ["&#106;avascript:alert(1)", "java&Tab;script:x", " \x01JaVaScRiPt:x", "&#x6A;avascript&colon;x"] {
            let html = format!("<a href=\"{href}\">x</a>");
            assert!(codes("t.html", MarkupKind::Html, &html).contains(&"T008"), "{href}");
        }
    }

    #[test]
    fn data_urls_follow_the_media_type() {
        let ok = r#"<img src="data:image/png;base64,AAAA"><img src="data:image/svg+xml;utf8,<svg/>">"#;
        assert!(codes("t.html", MarkupKind::Html, ok).is_empty());
        for bad in ["data:text/html,<b>", "data:application/xhtml+xml,x", "data:,x"] {
            let html = format!("<img src=\"{bad}\">");
            assert!(codes("t.html", MarkupKind::Html, &html).contains(&"T009"), "{bad}");
        }
        let font = "@font-face { src: url(data:application/font-woff2;base64,AAAA) }";
        assert!(codes("t.css", MarkupKind::Css, font).is_empty());
    }

    #[test]
    fn relative_urls_may_not_climb_out_of_the_package() {
        assert!(!climbs_out("tex/grain.png", 0));
        assert!(!climbs_out("../tex/grain.png", 1));
        assert!(climbs_out("../tex/grain.png", 0));
        assert!(climbs_out("a/../../b.png", 0));
        assert!(!climbs_out("/abs.png", 0));
    }

    #[test]
    fn css_escapes_and_comments_do_not_hide_code() {
        assert!(codes("t.css", MarkupKind::Css, r"a { background: \75\72\6c(https://evil.com/x) }").contains(&"T021"));
        assert!(codes("t.css", MarkupKind::Css, "a { width: expr/**/ession(alert(1)) }").contains(&"T022"));
        assert!(codes("t.css", MarkupKind::Css, r"a { x: e\78pression(1) }").contains(&"T022"));
        assert!(codes("t.css", MarkupKind::Css, "a { -moz-binding: url(x.xml#b) }").contains(&"T023"));
        assert!(codes("t.css", MarkupKind::Css, r#"@\69mport "x.css";"#).contains(&"T020"));
        assert!(codes("t.css", MarkupKind::Css, ":root { --grain: url(tex/grain.png); }").is_empty());
    }

    #[test]
    fn preprocessor_imports_must_stay_local() {
        assert!(codes("t.scss", MarkupKind::Scss, r#"@import "parts/base";"#).is_empty());
        assert!(codes("t.scss", MarkupKind::Scss, r#"@import "https://evil.com/x.css";"#).contains(&"T020"));
    }

    #[test]
    fn deep_css_nesting_is_refused() {
        let css = format!("a {{ b: {}1{} }}", "(".repeat(200), ")".repeat(200));
        assert!(codes("t.css", MarkupKind::Css, &css).contains(&"T024"));
    }

    #[test]
    fn svg_rules() {
        let svg = r#"<svg xmlns="http://www.w3.org/2000/svg"><path fill="url(#g)" d="M0 0"/></svg>"#;
        assert!(codes("i.svg", MarkupKind::Svg, svg).is_empty());
        let animate = r#"<svg xmlns="http://www.w3.org/2000/svg"><a><set attributeName="href" to="javascript:alert(1)"/></a></svg>"#;
        assert!(codes("i.svg", MarkupKind::Svg, animate).contains(&"T031"));
        let remote = r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink"><image xlink:href="https://evil.com/p.png"/></svg>"#;
        assert!(codes("i.svg", MarkupKind::Svg, remote).contains(&"T010"));
    }

    #[test]
    fn xml_entity_attacks_are_refused() {
        let xxe = r#"<?xml version="1.0"?><!DOCTYPE s [<!ENTITY x SYSTEM "file:///etc/passwd">]><svg xmlns="http://www.w3.org/2000/svg">&x;</svg>"#;
        assert!(codes("i.svg", MarkupKind::Svg, xxe).contains(&"T032"));
        let laughs = r#"<!DOCTYPE s [<!ENTITY a "lol"><!ENTITY b "&a;&a;&a;">]><svg xmlns="http://www.w3.org/2000/svg">&b;</svg>"#;
        assert!(codes("i.svg", MarkupKind::Svg, laughs).contains(&"T032"));
        let plain = r#"<!DOCTYPE svg [<!ENTITY ns_svg "http://www.w3.org/2000/svg">]><svg xmlns="&ns_svg;"/>"#;
        assert!(codes("i.svg", MarkupKind::Svg, plain).is_empty());
    }

    #[test]
    fn use_bombs_and_cycles_are_refused() {
        let mut svg = String::from(r#"<svg xmlns="http://www.w3.org/2000/svg"><g id="l0"><path d="M0 0"/></g>"#);
        for level in 1..12 {
            write!(svg, "<g id=\"l{level}\">").expect("string");
            for _ in 0..10 {
                write!(svg, "<use href=\"#l{}\"/>", level - 1).expect("string");
            }
            svg.push_str("</g>");
        }
        svg.push_str("</svg>");
        assert!(codes("i.svg", MarkupKind::Svg, &svg).contains(&"T035"));
        let cycle = r##"<svg xmlns="http://www.w3.org/2000/svg"><g id="a"><use href="#a"/></g></svg>"##;
        assert!(codes("i.svg", MarkupKind::Svg, cycle).contains(&"T035"));
    }

    #[test]
    fn noscript_is_read_both_ways() {
        let html = r#"<noscript><p title="</noscript><img src=x onerror=alert(1)>"></noscript>"#;
        assert!(codes("t.html", MarkupKind::Html, html).contains(&"T007"));
    }

    #[test]
    fn utf16_and_nul_tricks_are_noted_and_seen_through() {
        let mut bytes = vec![0xFF, 0xFE];
        bytes.extend("<script>x</script>".encode_utf16().flat_map(u16::to_le_bytes));
        let mut findings = Findings::default();
        scan("t.html", &bytes, MarkupKind::Html, &Limits::default(), &mut findings);
        let found: Vec<_> = findings.into_vec().into_iter().map(|f| f.code).collect();
        assert!(found.contains(&"T013") && found.contains(&"T001"), "{found:?}");
        assert!(codes("t.html", MarkupKind::Html, "<a href=\"java\0script:x\">").contains(&"T008"));
    }
}
