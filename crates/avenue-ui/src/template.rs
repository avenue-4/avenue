//! Template files: HTML with a handful of `av-` directives, parsed once into a tree the renderer walks.
//!
//! What an author can write:
//! - `{{ expression }}` in text and in attribute values;
//! - `av-if="expression"`: the element exists only while the expression is true;
//! - `av-for="item in list"` or `av-for="(item, index) in list"`: one element per item;
//! - `class:name="expression"`: the class is there while the expression is true;
//! - `on:click="call('sim.setSpeed', 2)"`: what a click does (see [`crate::call::UiAction`]); on a text field's
//!   element (`data-field="name"`), `on:commit` is what Enter or a press elsewhere does with the text typed in it;
//! - `<av-slot name="...">default</av-slot>`, `<av-extend template="...">`, `<av-fill slot="...">`,
//!   `<av-include template="..."/>`, `<av-icon name="..."/>`, `<av-view name="..."/>` and the components
//!   (`<av-panel>`, `<av-button>`, ...), all handled by [`crate::render`];
//! - one or more `<style>` blocks, collected into [`Template::style`].
//!
//! The parser is strict where a mistake would otherwise show up as a strange layout: an unclosed or mismatched
//! tag, a broken expression and a `<script>` are errors with a line number.

use std::fmt;

use crate::expr::Expr;
use crate::tree::is_void;

/// A piece of text or of an attribute value.
#[derive(Clone, Debug, PartialEq)]
pub enum Segment {
    Lit(String),
    Expr(Expr),
}

/// `av-for`: the item's name, the index's name if asked for, the list.
#[derive(Clone, Debug, PartialEq)]
pub struct Repeat {
    pub item: String,
    pub index: Option<String>,
    pub list: Expr,
}

/// A node of a parsed template.
#[derive(Clone, Debug, PartialEq)]
pub enum TNode {
    Text(Vec<Segment>),
    Element(TElement),
}

/// An element of a parsed template, its directives taken apart.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TElement {
    pub tag: String,
    /// The plain attributes, in source order.
    pub attrs: Vec<(String, Vec<Segment>)>,
    pub cond: Option<Expr>,
    pub repeat: Option<Repeat>,
    /// `class:name="expr"`.
    pub classes: Vec<(String, Expr)>,
    /// `on:event="expr"`.
    pub events: Vec<(String, Expr)>,
    pub children: Vec<TNode>,
    pub line: usize,
}

impl TElement {
    /// A plain attribute's value when it has no interpolation.
    #[must_use]
    pub fn literal_attr(&self, name: &str) -> Option<&str> {
        let (_, segments) = self.attrs.iter().find(|(n, _)| n == name)?;
        match segments.as_slice() {
            [] => Some(""),
            [Segment::Lit(text)] => Some(text),
            _ => None,
        }
    }
}

/// A parsed template file.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Template {
    pub nodes: Vec<TNode>,
    /// The text of the file's `<style>` blocks, joined.
    pub style: String,
}

/// Why a template did not parse.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TemplateError {
    pub line: usize,
    pub message: String,
}

impl fmt::Display for TemplateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "line {}: {}", self.line, self.message)
    }
}

impl std::error::Error for TemplateError {}

struct Parser<'a> {
    src: &'a str,
    at: usize,
    style: String,
    /// How many elements are open now.
    depth: usize,
}

/// The deepest nesting of elements a template may have; deeper input is an error, not a stack overflow.
pub const MAX_PARSE_ELEMENT_DEPTH: usize = 128;

fn decode_entities(text: &str) -> String {
    if !text.contains('&') {
        return text.to_owned();
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find('&') {
        out.push_str(&rest[..start]);
        rest = &rest[start..];
        let end = rest.find(';').filter(|end| *end <= 10);
        let decoded = end.and_then(|end| {
            let name = &rest[1..end];
            Some(match name {
                "amp" => '&',
                "lt" => '<',
                "gt" => '>',
                "quot" => '"',
                "apos" => '\'',
                "nbsp" => '\u{a0}',
                "middot" => '\u{b7}',
                "times" => '\u{d7}',
                "sect" => '\u{a7}',
                _ => {
                    let code = name.strip_prefix('#')?;
                    let value = match code.strip_prefix(['x', 'X']) {
                        Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                        None => code.parse().ok()?,
                    };
                    char::from_u32(value)?
                }
            })
        });
        match (decoded, end) {
            (Some(c), Some(end)) => {
                out.push(c);
                rest = &rest[end + 1..];
            }
            _ => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

impl<'a> Parser<'a> {
    fn line(&self, at: usize) -> usize {
        self.src[..at.min(self.src.len())].bytes().filter(|b| *b == b'\n').count() + 1
    }

    fn error<T>(&self, at: usize, message: impl Into<String>) -> Result<T, TemplateError> {
        Err(TemplateError { line: self.line(at), message: message.into() })
    }

    fn rest(&self) -> &'a str {
        &self.src[self.at..]
    }

    fn skip_whitespace(&mut self) {
        let trimmed = self.rest().trim_start();
        self.at = self.src.len() - trimmed.len();
    }

    /// Text or an attribute value with its `{{ }}` parts parsed.
    fn segments(&self, text: &str, at: usize) -> Result<Vec<Segment>, TemplateError> {
        let mut out = Vec::new();
        let mut rest = text;
        while let Some(open) = rest.find("{{") {
            if open > 0 {
                out.push(Segment::Lit(decode_entities(&rest[..open])));
            }
            let Some(close) = rest[open..].find("}}") else {
                return self.error(at, "'{{' without '}}'");
            };
            let source = &rest[open + 2..open + close];
            match Expr::parse(source.trim()) {
                Ok(expr) => out.push(Segment::Expr(expr)),
                Err(e) => return self.error(at, format!("in {{{{{source}}}}}: {e}")),
            }
            rest = &rest[open + close + 2..];
        }
        if !rest.is_empty() {
            out.push(Segment::Lit(decode_entities(rest)));
        }
        Ok(out)
    }

    fn expr(&self, source: &str, at: usize, what: &str) -> Result<Expr, TemplateError> {
        Expr::parse(source.trim()).or_else(|e| self.error(at, format!("in {what}=\"{source}\": {e}")))
    }

    /// Nodes up to the closing tag of `parent` (consumed), or to the end of the file at the top level.
    fn nodes(&mut self, parent: Option<(&str, usize)>) -> Result<Vec<TNode>, TemplateError> {
        let mut out = Vec::new();
        loop {
            let rest = self.rest();
            if rest.is_empty() {
                return match parent {
                    None => Ok(out),
                    Some((tag, at)) => self.error(at, format!("<{tag}> is never closed")),
                };
            }
            if let Some(after) = rest.strip_prefix("<!--") {
                let Some(end) = after.find("-->") else { return self.error(self.at, "comment is never closed") };
                self.at += 4 + end + 3;
            } else if let Some(after) = rest.strip_prefix("</") {
                let Some(end) = after.find('>') else {
                    return self.error(self.at, "closing tag is never finished");
                };
                let name = after[..end].trim();
                let at = self.at;
                self.at += 2 + end + 1;
                return match parent {
                    Some((tag, _)) if tag == name => Ok(out),
                    Some((tag, _)) => self.error(at, format!("</{name}> closes <{tag}>")),
                    None => self.error(at, format!("</{name}> closes nothing")),
                };
            } else if rest.starts_with('<') && rest[1..].starts_with(|c: char| c.is_ascii_alphabetic()) {
                if let Some(element) = self.element()? {
                    out.push(TNode::Element(element));
                }
            } else {
                let first = rest.chars().next().map_or(0, char::len_utf8);
                let end = rest[first..].find('<').map_or(rest.len(), |i| i + first);
                let text = &rest[..end];
                let at = self.at;
                self.at += end;
                // Indentation between elements is not content.
                if text.trim().is_empty() && text.contains('\n') {
                    continue;
                }
                let mut collapsed = String::with_capacity(text.len());
                let mut space = false;
                for c in text.chars() {
                    if c.is_ascii_whitespace() {
                        space = true;
                    } else {
                        if space {
                            collapsed.push(' ');
                        }
                        space = false;
                        collapsed.push(c);
                    }
                }
                if space {
                    collapsed.push(' ');
                }
                out.push(TNode::Text(self.segments(&collapsed, at)?));
            }
        }
    }

    /// One element, from its `<`. `None` for a `<style>` block (collected).
    fn element(&mut self) -> Result<Option<TElement>, TemplateError> {
        if self.depth >= MAX_PARSE_ELEMENT_DEPTH {
            return self.error(self.at, format!("elements are nested more than {MAX_PARSE_ELEMENT_DEPTH} deep"));
        }
        self.depth += 1;
        let result = self.element_inner();
        self.depth -= 1;
        result
    }

    fn element_inner(&mut self) -> Result<Option<TElement>, TemplateError> {
        let start = self.at;
        self.at += 1;
        let name_len = self.rest().find(|c: char| !(c.is_ascii_alphanumeric() || c == '-' || c == ':')).unwrap_or(0);
        let tag = self.rest()[..name_len].to_ascii_lowercase();
        self.at += name_len;
        let mut element = TElement { tag, line: self.line(start), ..TElement::default() };
        let mut closed = false;
        loop {
            self.skip_whitespace();
            let rest = self.rest();
            if rest.starts_with("/>") {
                self.at += 2;
                closed = true;
                break;
            }
            if rest.starts_with('>') {
                self.at += 1;
                break;
            }
            if rest.is_empty() {
                return self.error(start, format!("<{}> is never finished", element.tag));
            }
            let at = self.at;
            let name_len = rest.find(|c: char| c.is_ascii_whitespace() || matches!(c, '=' | '>' | '/')).unwrap_or(0);
            if name_len == 0 {
                let found: String = rest.chars().take(1).collect();
                return self.error(at, format!("unexpected {found:?} in <{}>", element.tag));
            }
            let name = &rest[..name_len];
            self.at += name_len;
            self.skip_whitespace();
            let mut value = "";
            if self.rest().starts_with('=') {
                self.at += 1;
                self.skip_whitespace();
                let rest = self.rest();
                if let Some(quote) = rest.chars().next().filter(|c| matches!(c, '"' | '\'')) {
                    let Some(end) = rest[1..].find(quote) else {
                        return self.error(at, format!("the value of {name} is never closed"));
                    };
                    value = &rest[1..=end];
                    self.at += end + 2;
                } else {
                    let end = rest.find(|c: char| c.is_ascii_whitespace() || c == '>').unwrap_or(rest.len());
                    value = &rest[..end];
                    self.at += end;
                }
            }
            self.attribute(&mut element, name, value, at)?;
        }
        if element.tag == "script" {
            return self.error(start, "<script> is not supported: use expressions, on:click and components");
        }
        if element.tag == "style" {
            if !closed {
                let Some(end) = self.rest().find("</style>") else {
                    return self.error(start, "<style> is never closed");
                };
                self.style.push_str(&self.rest()[..end]);
                self.style.push('\n');
                self.at += end + "</style>".len();
            }
            return Ok(None);
        }
        if !closed && !is_void(&element.tag) {
            let tag = element.tag.clone();
            element.children = self.nodes(Some((&tag, start)))?;
        }
        Ok(Some(element))
    }

    fn attribute(&self, element: &mut TElement, name: &str, value: &str, at: usize) -> Result<(), TemplateError> {
        if name == "av-if" {
            element.cond = Some(self.expr(value, at, name)?);
        } else if name == "av-for" {
            let Some((vars, list)) = value.split_once(" in ") else {
                return self.error(at, format!("av-for=\"{value}\" must read \"item in list\""));
            };
            let vars = vars.trim().trim_start_matches('(').trim_end_matches(')');
            let (item, index) = match vars.split_once(',') {
                Some((item, index)) => (item.trim(), Some(index.trim().to_owned())),
                None => (vars.trim(), None),
            };
            let named = |n: &str| !n.is_empty() && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
            if !named(item) || index.as_deref().is_some_and(|i| !named(i)) {
                return self.error(at, format!("av-for=\"{value}\": bad variable name"));
            }
            element.repeat = Some(Repeat { item: item.to_owned(), index, list: self.expr(list, at, name)? });
        } else if let Some(class) = name.strip_prefix("class:") {
            element.classes.push((class.to_owned(), self.expr(value, at, name)?));
        } else if let Some(event) = name.strip_prefix("on:") {
            element.events.push((event.to_owned(), self.expr(value, at, name)?));
        } else {
            element.attrs.push((name.to_owned(), self.segments(value, at)?));
        }
        Ok(())
    }
}

impl Template {
    /// Parses a template file.
    pub fn parse(src: &str) -> Result<Template, TemplateError> {
        let mut parser = Parser { src, at: 0, style: String::new(), depth: 0 };
        let nodes = parser.nodes(None)?;
        Ok(Template { nodes, style: parser.style })
    }

    /// When the file is `<av-extend template="x">...</av-extend>` and nothing else: `x`.
    #[must_use]
    pub fn extends(&self) -> Option<&str> {
        match self.nodes.as_slice() {
            [TNode::Element(e)] if e.tag == "av-extend" => e.literal_attr("template"),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deeply_nested_elements_are_an_error() {
        assert!(Template::parse(&"<b>".repeat(500)).is_err());
        let deep = format!("{}{}", "<b>".repeat(500), "</b>".repeat(500));
        let error = Template::parse(&deep).expect_err("too deep");
        assert!(error.message.contains("nested"), "{error}");
        let fine = format!("{}{}", "<b>".repeat(100), "</b>".repeat(100));
        assert!(Template::parse(&fine).is_ok());
    }

    fn only_element(t: &Template) -> &TElement {
        match t.nodes.as_slice() {
            [TNode::Element(e)] => e,
            other => panic!("expected one element, got {other:?}"),
        }
    }

    /// The directives are what makes a template live; each must end up in its own field so the renderer never
    /// looks at attribute names again.
    #[test]
    fn directives_are_taken_out_of_the_attributes() {
        let t = Template::parse(
            r#"<button av-for="(s, i) in speeds" av-if="s.shown" class="spd" class:on="speed == s.id"
                       on:click="call('sim.setSpeed', s.id)" title="Speed {{ i }}">{{ s.label }}</button>"#,
        )
        .unwrap();
        let e = only_element(&t);
        assert_eq!(e.tag, "button");
        let repeat = e.repeat.as_ref().unwrap();
        assert_eq!((repeat.item.as_str(), repeat.index.as_deref()), ("s", Some("i")));
        assert!(e.cond.is_some());
        assert_eq!(e.classes.len(), 1);
        assert_eq!(e.classes[0].0, "on");
        assert_eq!(e.events[0].0, "click");
        assert_eq!(e.attrs.iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>(), ["class", "title"]);
        assert!(matches!(e.attrs[1].1.as_slice(), [Segment::Lit(l), Segment::Expr(_)] if l == "Speed "));
        assert!(matches!(e.children.as_slice(), [TNode::Text(s)] if matches!(s.as_slice(), [Segment::Expr(_)])));
    }

    /// Authors indent their files; the indentation must not become text nodes, while a space inside a sentence
    /// stays.
    #[test]
    fn indentation_is_not_content() {
        let t = Template::parse("<div>\n  <b>Funds</b>\n  <span>a  \n b</span> tail\n</div>").unwrap();
        let e = only_element(&t);
        assert_eq!(e.children.len(), 3);
        assert!(
            matches!(&e.children[1], TNode::Element(s) if matches!(s.children.as_slice(), [TNode::Text(t)] if t == &[Segment::Lit("a b".into())]))
        );
        assert!(matches!(&e.children[2], TNode::Text(t) if t == &[Segment::Lit(" tail ".into())]));
    }

    /// A theme author's mistake must be reported with the line it is on, and the game then falls back to the
    /// Core template instead of showing a broken HUD.
    #[test]
    fn mistakes_are_errors_with_a_line() {
        let unclosed = Template::parse("<div>\n<span>\n</div>").unwrap_err();
        assert_eq!(unclosed.line, 3);
        assert!(unclosed.message.contains("closes <span>"), "{unclosed}");
        let bad_expr = Template::parse("<p>\n{{ funds. }}</p>").unwrap_err();
        assert_eq!(bad_expr.line, 1);
        assert!(Template::parse("<div>").is_err());
        assert!(Template::parse("</div>").is_err());
        assert!(Template::parse("<p av-for=\"x of y\"></p>").is_err());
        assert!(Template::parse("<p title=\"{{ open\"></p>").is_err());
        let script = Template::parse("<script>alert(1)</script>").unwrap_err();
        assert!(script.message.contains("not supported"));
    }

    /// A file cut off inside a closing tag must be reported, not read past its end.
    #[test]
    fn parse_unterminated_closing_tag_is_an_error() {
        assert!(Template::parse("<div></div").is_err());
        let cut = Template::parse("<div>\n</div").unwrap_err();
        assert_eq!(cut.line, 2);
        assert!(cut.message.contains("never finished"), "{cut}");
        for src in ["<div></", "<div></ ", "</div", "<div></d\u{e9}"] {
            assert!(Template::parse(src).is_err(), "{src:?}");
        }
    }

    /// The error quotes the offending character, which may take more than one byte.
    #[test]
    fn parse_non_ascii_unterminated_attribute_is_an_error() {
        let e = Template::parse("<a \u{e9}").unwrap_err();
        assert!(e.message.contains('\u{e9}'), "{e}");
    }

    /// Truncated and non-ASCII input never panics: it parses or it is an error.
    #[test]
    fn truncated_and_non_ascii_input_does_not_panic() {
        for src in ["<div \u{e9}=\"1\">", "<div\u{e9}", "<a\u{1f600}", "<div a=\u{e9}", "<div a=\"\u{e9}"] {
            assert!(Template::parse(src).is_err(), "{src:?}");
        }
        // A '<' that starts no tag is text.
        for src in ["</", "<", "<\u{e9}", "&\u{e9};", "a & \u{e9}"] {
            let _ = Template::parse(src);
        }
        let full = "<!--\u{e9}--><p \u{e9}='\u{e9}' t=\"{{ 'a' }}\">&\u{e9}; &amp;</p><style>\u{e9}</style>";
        for (end, _) in full.char_indices() {
            let _ = Template::parse(&full[..end]);
        }
    }

    /// A mod fragment carries its own `<style>`; it is collected for the host to scope, not left in the tree.
    #[test]
    fn style_blocks_are_collected() {
        let t = Template::parse("<div class=\"grid\"></div>\n<style>\n.grid { display: grid; }\n</style>").unwrap();
        assert_eq!(t.nodes.len(), 1);
        assert!(t.style.contains(".grid { display: grid; }"));
    }

    /// Void elements, self-closing custom elements and entities all parse without a closing tag.
    #[test]
    fn void_and_self_closing_elements() {
        let t = Template::parse("<img src=\"a.png\"><av-slot name=\"bar-right\"/><p>a &amp; b &sect;1</p>").unwrap();
        assert_eq!(t.nodes.len(), 3);
        assert!(
            matches!(&t.nodes[2], TNode::Element(p) if matches!(p.children.as_slice(), [TNode::Text(s)] if s == &[Segment::Lit("a & b \u{a7}1".into())]))
        );
    }

    /// The partial-override form is recognised by its single root, so the loader knows which Core template the
    /// file builds on.
    #[test]
    fn an_extending_template_names_its_base() {
        let t =
            Template::parse("<av-extend template=\"status-bar\"><av-fill slot=\"bar-left\">x</av-fill></av-extend>")
                .unwrap();
        assert_eq!(t.extends(), Some("status-bar"));
        assert_eq!(Template::parse("<div></div>").unwrap().extends(), None);
    }
}
