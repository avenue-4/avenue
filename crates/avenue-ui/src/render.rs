//! Turns the templates of a [`ThemeSet`] and a state into the abstract UI tree.
//!
//! The entry template is `hud`. What the special tags do:
//! - `<av-include template="x" key="value"/>`: the template `x` from the top layer that has it; the other
//!   attributes are its `props`;
//! - `<av-slot name="s">default</av-slot>`: a hole. It shows what the includer filled it with, or its default.
//!   The standard slots ([`crate::theme::SLOTS`]) also receive the mods' fragments, after their own content;
//! - `<av-extend template="x"><av-fill slot="s">...</av-fill></av-extend>`: the template `x` with some of its
//!   slots filled. A template that extends its own name gets the version from the layer below: that is how a
//!   theme adds to a Core template without copying it;
//! - `<av-icon name="n" color="..."/>`: the icon inlined as `<svg class="av-icon">`, `currentColor` resolved;
//! - `<av-view name="minimap"/>`: a transparent hole the game draws into;
//! - `<av-anything ...>`: a component, when a template of that name exists. Its attributes are `props`, its
//!   children fill its default slot, and `class`, `id`, `style`, `class:` and `on:` go to its root element.
//!
//! A mistake in a template (unknown template, bad call) is reported and that piece is left out; the rest of the
//! HUD renders.

use std::collections::HashMap;

use serde_json::{Map, Value};

use crate::call::{UiAction, UiCall};
use crate::expr::{Scope, display, truthy};
use crate::template::{Segment, TElement, TNode, Template};
use crate::theme::{SLOTS, ThemeSet, UiError};
use crate::tree::{Element, Node};

/// The template every render starts from.
pub const ROOT_TEMPLATE: &str = "hud";
/// The id of the root element of the rendered tree.
pub const ROOT_ID: &str = "av-root";
/// The prefix of the attributes that carry an element's actions (`data-av-on-click`).
pub const EVENT_ATTR_PREFIX: &str = "data-av-on-";

/// How deep templates may nest before it is taken for a cycle.
const MAX_DEPTH: usize = 24;

/// The most template elements one render may visit (an `av-for` iteration counts each time).
pub const MAX_RENDER_VISITS: usize = 50_000;
/// The most nodes one render may produce.
pub const MAX_RENDER_NODES: usize = 20_000;
/// The deepest nesting of the rendered tree; the renderers and the document builder recurse as deep as this.
pub const MAX_TREE_DEPTH: usize = 256;

type Fills = HashMap<String, Vec<Node>>;

/// Renders trees; keeps the parsed icons between renders.
#[derive(Debug, Default)]
pub struct Renderer {
    /// Icons by name and colour.
    icons: HashMap<(String, String), Option<Node>>,
}

/// Where a piece of template is being rendered: which template it is, what its slots were filled with.
struct Frame<'f> {
    name: &'f str,
    /// The index of the layer the template came from.
    layer: usize,
    /// The theme or mod the template belongs to, for messages.
    source: &'f str,
    fills: &'f Fills,
}

struct Pass<'t> {
    themes: &'t ThemeSet,
    icons: &'t mut HashMap<(String, String), Option<Node>>,
    errors: Vec<UiError>,
    depth: usize,
    /// Template elements visited so far, held to [`MAX_RENDER_VISITS`].
    visits: usize,
    /// Nodes produced so far, held to [`MAX_RENDER_NODES`].
    produced: usize,
    /// How deep the element in progress is, held to [`MAX_TREE_DEPTH`].
    tree_depth: usize,
    /// Set once a budget ran out: the rest of the render is skipped.
    aborted: bool,
    /// The mod whose fragment is being rendered, with every template it pulls in.
    fragment: Option<String>,
}

impl Renderer {
    /// Renders the HUD for `state` (the JSON form of a snapshot, plus `local`). Returns the tree and what went
    /// wrong on the way.
    pub fn render(&mut self, themes: &ThemeSet, state: &Value) -> (Node, Vec<UiError>) {
        let mut pass = Pass {
            themes,
            icons: &mut self.icons,
            errors: Vec::new(),
            depth: 0,
            visits: 0,
            produced: 0,
            tree_depth: 0,
            aborted: false,
            fragment: None,
        };
        let mut root = Element::new("div");
        root.set_attr("id", ROOT_ID);
        root.set_attr("class", ROOT_ID);
        root.set_attr("data-av-theme", themes.id());
        let scope = Scope::new(state);
        pass.template(ROOT_TEMPLATE, usize::MAX, &scope, &Fills::new(), 0, &mut root.children);
        (Node::Element(root), pass.errors)
    }

    /// Forgets the parsed icons: call after the themes changed.
    pub fn clear(&mut self) {
        self.icons.clear();
    }
}

/// Joins the parts of a text or of an attribute value.
fn text_of(segments: &[Segment], scope: &Scope<'_>) -> String {
    let mut out = String::new();
    for segment in segments {
        match segment {
            Segment::Lit(text) => out.push_str(text),
            Segment::Expr(expr) => out.push_str(&display(&expr.eval(scope))),
        }
    }
    out
}

/// An attribute's value as data: a lone `{{ expr }}` keeps its type, anything else is text.
fn value_of(segments: &[Segment], scope: &Scope<'_>) -> Value {
    match segments {
        [] => Value::Bool(true),
        [Segment::Expr(expr)] => expr.eval(scope),
        _ => Value::String(text_of(segments, scope)),
    }
}

impl Pass<'_> {
    fn error(&mut self, frame: &Frame<'_>, line: usize, message: String) {
        let file = if frame.name.is_empty() { String::new() } else { format!("templates/{}.html", frame.name) };
        let error = UiError { source: frame.source.to_owned(), file, line, message };
        if !self.errors.contains(&error) {
            self.errors.push(error);
        }
    }

    /// Renders the template `name` from the highest layer below `below`.
    fn template(
        &mut self,
        name: &str,
        below: usize,
        scope: &Scope<'_>,
        fills: &Fills,
        line: usize,
        out: &mut Vec<Node>,
    ) -> bool {
        let themes = self.themes;
        let Some((layer, template)) = themes.template(name, below) else {
            return false;
        };
        let source = themes.layers[layer].id.as_str();
        let frame = Frame { name, layer, source, fills };
        if self.depth >= MAX_DEPTH {
            self.error(&frame, line, format!("the template {name:?} includes itself"));
            return true;
        }
        self.depth += 1;
        self.nodes(&template.nodes, scope, &frame, out);
        self.depth -= 1;
        true
    }

    /// Counts a visit and `nodes` produced; false (after reporting it once) when the render ran out of budget.
    fn spend(&mut self, frame: &Frame<'_>, line: usize, nodes: usize) -> bool {
        if self.aborted {
            return false;
        }
        self.visits += 1;
        self.produced += nodes;
        if self.visits > MAX_RENDER_VISITS || self.produced > MAX_RENDER_NODES {
            self.aborted = true;
            let message = format!(
                "the render was stopped: it passed {MAX_RENDER_VISITS} template visits or {MAX_RENDER_NODES} nodes"
            );
            self.error(frame, line, message);
            return false;
        }
        true
    }

    fn nodes(&mut self, nodes: &[TNode], scope: &Scope<'_>, frame: &Frame<'_>, out: &mut Vec<Node>) {
        for node in nodes {
            if self.aborted {
                return;
            }
            match node {
                TNode::Text(segments) => {
                    if self.spend(frame, 0, 1) {
                        out.push(Node::Text(text_of(segments, scope)));
                    }
                }
                TNode::Element(element) => self.repeated(element, scope, frame, out),
            }
        }
    }

    /// `av-for` and `av-if`, then the element itself.
    fn repeated(&mut self, element: &TElement, scope: &Scope<'_>, frame: &Frame<'_>, out: &mut Vec<Node>) {
        let Some(repeat) = &element.repeat else {
            if element.cond.as_ref().is_none_or(|cond| truthy(&cond.eval(scope))) {
                self.element(element, scope, frame, out);
            } else {
                // A hidden element leaves a marker, so the parent's children keep their places (and their
                // document nodes) when a tooltip, a toast or a window comes and goes.
                out.push(Node::Element(placeholder()));
            }
            return;
        };
        let list = repeat.list.eval(scope);
        let items: Vec<Value> = match list {
            Value::Array(items) => items,
            Value::Object(map) => map.into_iter().map(|(_, v)| v).collect(),
            // `av-for="i in 3"`: 0, 1, 2.
            Value::Number(n) => (0..n.as_u64().unwrap_or(0).min(1000)).map(Value::from).collect(),
            _ => Vec::new(),
        };
        for (index, item) in items.into_iter().enumerate() {
            if self.aborted {
                return;
            }
            let mut inner = scope.with(&repeat.item, item);
            if let Some(name) = &repeat.index {
                inner = inner.with(name, Value::from(index));
            }
            if element.cond.as_ref().is_none_or(|cond| truthy(&cond.eval(&inner))) {
                self.element(element, &inner, frame, out);
            }
        }
    }

    fn element(&mut self, element: &TElement, scope: &Scope<'_>, frame: &Frame<'_>, out: &mut Vec<Node>) {
        if !self.spend(frame, element.line, 1) {
            return;
        }
        if self.tree_depth >= MAX_TREE_DEPTH {
            self.error(frame, element.line, format!("elements are nested more than {MAX_TREE_DEPTH} deep"));
            return;
        }
        self.tree_depth += 1;
        self.element_inner(element, scope, frame, out);
        self.tree_depth -= 1;
    }

    fn element_inner(&mut self, element: &TElement, scope: &Scope<'_>, frame: &Frame<'_>, out: &mut Vec<Node>) {
        match element.tag.as_str() {
            "av-slot" => self.slot(element, scope, frame, out),
            "av-include" => {
                let Some(name) = self.template_attr(element, scope, frame) else { return };
                let props = self.props(element, scope, &["template"]);
                let inner = Scope::new(scope.state).with("props", props);
                if !self.template(&name, usize::MAX, &inner, &Fills::new(), element.line, out) {
                    self.error(frame, element.line, format!("no template {name:?}"));
                }
            }
            "av-extend" => {
                let Some(name) = self.template_attr(element, scope, frame) else { return };
                // What this template was filled with passes through, under what it fills itself.
                let mut fills = frame.fills.clone();
                fills.extend(self.fills(element, scope, frame));
                let below = if name == frame.name { frame.layer } else { usize::MAX };
                let props = scope.locals.iter().rev().find(|(n, _)| n == "props").map(|(_, v)| Value::clone(v));
                let inner = Scope::new(scope.state).with("props", props.unwrap_or(Value::Null));
                if !self.template(&name, below, &inner, &fills, element.line, out) {
                    self.error(frame, element.line, format!("no template {name:?} to extend"));
                }
            }
            "av-fill" => {
                self.error(frame, element.line, "<av-fill> only works inside <av-extend> or a component".into());
            }
            "av-icon" => self.icon(element, scope, frame, out),
            "av-view" => {
                let mut view = Element::new("div");
                view.set_attr("class", "av-view");
                self.attributes(element, scope, frame, &mut view, &["name"]);
                let name = self.props(element, scope, &[])["name"].as_str().unwrap_or_default().to_owned();
                view.set_attr("data-av-view", name);
                out.push(Node::Element(view));
            }
            tag if tag.starts_with("av-") => self.component(element, scope, frame, out),
            _ => {
                let mut rendered = Element::new(&element.tag);
                self.attributes(element, scope, frame, &mut rendered, &[]);
                self.nodes(&element.children, scope, frame, &mut rendered.children);
                out.push(Node::Element(rendered));
            }
        }
    }

    fn template_attr(&mut self, element: &TElement, scope: &Scope<'_>, frame: &Frame<'_>) -> Option<String> {
        let name = element.attrs.iter().find(|(n, _)| n == "template").map(|(_, v)| text_of(v, scope));
        if name.as_deref().is_none_or(str::is_empty) {
            self.error(frame, element.line, format!("<{}> needs template=\"name\"", element.tag));
            return None;
        }
        name
    }

    /// The element's plain attributes as an object, minus `skip`.
    fn props(&self, element: &TElement, scope: &Scope<'_>, skip: &[&str]) -> Value {
        let mut props = Map::new();
        for (name, segments) in &element.attrs {
            if !skip.contains(&name.as_str()) {
                props.insert(name.clone(), value_of(segments, scope));
            }
        }
        Value::Object(props)
    }

    /// Copies attributes, conditional classes and events onto a rendered element.
    fn attributes(
        &mut self,
        element: &TElement,
        scope: &Scope<'_>,
        frame: &Frame<'_>,
        rendered: &mut Element,
        skip: &[&str],
    ) {
        for (name, segments) in &element.attrs {
            if skip.contains(&name.as_str()) {
                continue;
            }
            if is_action_attr(name) {
                self.error(frame, element.line, format!("{name} is reserved: write on:<event>"));
                continue;
            }
            match value_of(segments, scope) {
                // `disabled="{{ false }}"` leaves the attribute out; `{{ true }}` gives a bare one.
                Value::Bool(false) | Value::Null if !segments.is_empty() => {}
                Value::Bool(true) => rendered.set_attr(name, ""),
                value if name == "class" => {
                    for class in display(&value).split_ascii_whitespace() {
                        rendered.add_class(class);
                    }
                }
                value => rendered.set_attr(name, display(&value)),
            }
        }
        for (class, cond) in &element.classes {
            if truthy(&cond.eval(scope)) {
                rendered.add_class(class);
            }
        }
        for (event, expr) in &element.events {
            let action = expr
                .as_actions(scope)
                .ok_or_else(|| "expected call(...), set(...) or toggle(...)".to_owned())
                .and_then(|steps| {
                    let mut actions = steps
                        .iter()
                        .map(|(function, args)| UiAction::parse(function, args).map_err(|e| e.to_string()))
                        .map(|action| action.and_then(|action| self.own_mod_only(action)))
                        .collect::<Result<Vec<_>, _>>()?;
                    Ok(if actions.len() == 1 { actions.remove(0) } else { UiAction::Sequence(actions) })
                });
            match action {
                Ok(action) => rendered.set_attr(&format!("{EVENT_ATTR_PREFIX}{event}"), action.encode()),
                Err(message) => self.error(frame, element.line, format!("on:{event}: {message}")),
            }
        }
    }

    /// Inside a mod's fragment `mod.action` may only name that mod.
    fn own_mod_only(&self, action: UiAction) -> Result<UiAction, String> {
        match (&self.fragment, &action) {
            (Some(own), UiAction::Call(UiCall::ModAction { mod_id, .. })) if mod_id != own => {
                Err(format!("mod.action: the fragment of {own:?} may not act for the mod {mod_id:?}"))
            }
            _ => Ok(action),
        }
    }

    /// The fills an `<av-extend>` or a component call gives: each `<av-fill slot>` child, and the other children
    /// as the default slot. Rendered here, in the caller's scope.
    fn fills(&mut self, element: &TElement, scope: &Scope<'_>, frame: &Frame<'_>) -> Fills {
        let mut fills = Fills::new();
        let mut default = Vec::new();
        for child in &element.children {
            match child {
                TNode::Element(fill) if fill.tag == "av-fill" => {
                    if fill.cond.as_ref().is_some_and(|cond| !truthy(&cond.eval(scope))) {
                        continue;
                    }
                    let slot = fill.literal_attr("slot").unwrap_or("default").to_owned();
                    let mut nodes = Vec::new();
                    self.nodes(&fill.children, scope, frame, &mut nodes);
                    fills.entry(slot).or_default().extend(nodes);
                }
                other => self.nodes(std::slice::from_ref(other), scope, frame, &mut default),
            }
        }
        if !default.is_empty() {
            fills.entry("default".to_owned()).or_default().extend(default);
        }
        fills
    }

    fn slot(&mut self, element: &TElement, scope: &Scope<'_>, frame: &Frame<'_>, out: &mut Vec<Node>) {
        let name = element.literal_attr("name").unwrap_or("default");
        match frame.fills.get(name) {
            Some(filled) => out.extend(filled.iter().cloned()),
            None => self.nodes(&element.children, scope, frame, out),
        }
        if !SLOTS.contains(&name) {
            return;
        }
        let themes = self.themes;
        for fragment in themes.fragments.iter().filter(|f| f.slot == name) {
            let mut wrapper = Element::new("div");
            wrapper.set_attr("class", "av-fragment");
            wrapper.set_attr("data-av-fragment", fragment.mod_id.as_str());
            wrapper.set_attr("data-av-slot", name);
            let data = scope.state.get("mods").and_then(|mods| mods.get(&fragment.mod_id)).cloned();
            let inner = Scope::new(scope.state).with("mod", data.unwrap_or(Value::Null));
            let no_fills = Fills::new();
            let fragment_frame = Frame { name: "", layer: usize::MAX, source: &fragment.mod_id, fills: &no_fills };
            self.depth += 1;
            if self.depth < MAX_DEPTH {
                let outer = self.fragment.replace(fragment.mod_id.clone());
                self.nodes(&fragment.template.nodes, &inner, &fragment_frame, &mut wrapper.children);
                self.fragment = outer;
            }
            self.depth -= 1;
            out.push(Node::Element(wrapper));
        }
    }

    fn component(&mut self, element: &TElement, scope: &Scope<'_>, frame: &Frame<'_>, out: &mut Vec<Node>) {
        const ROOT_ATTRS: [&str; 3] = ["class", "id", "style"];
        if self.themes.template(&element.tag, usize::MAX).is_none() {
            self.error(frame, element.line, format!("unknown component <{}>", element.tag));
            return;
        }
        let fills = self.fills(element, scope, frame);
        let props = self.props(element, scope, &ROOT_ATTRS);
        let inner = Scope::new(scope.state).with("props", props);
        let first = out.len();
        self.template(&element.tag, usize::MAX, &inner, &fills, element.line, out);
        // What the caller wrote about the element as a whole lands on the component's root.
        if let Some(Node::Element(root)) = out.get_mut(first) {
            let call_site = TElement {
                attrs: element
                    .attrs
                    .iter()
                    .filter(|(n, _)| {
                        ROOT_ATTRS.contains(&n.as_str()) || (n.starts_with("data-") && !n.starts_with("data-av-"))
                    })
                    .cloned()
                    .collect(),
                classes: element.classes.clone(),
                events: element.events.clone(),
                line: element.line,
                ..TElement::default()
            };
            let mut root_owned = std::mem::take(root);
            self.attributes(&call_site, scope, frame, &mut root_owned, &[]);
            if let Some(Node::Element(root)) = out.get_mut(first) {
                *root = root_owned;
            }
        }
    }

    fn icon(&mut self, element: &TElement, scope: &Scope<'_>, frame: &Frame<'_>, out: &mut Vec<Node>) {
        let props = self.props(element, scope, &[]);
        let name = props["name"].as_str().unwrap_or_default().to_owned();
        let asked = props["color"].as_str().unwrap_or("var(--av-icon-color)");
        let themes = self.themes;
        // The SVG is drawn as a picture of its own, where the page's `currentColor` does not reach: the colour
        // is written into it. A token is looked up; anything else is taken as a colour.
        let color = match asked.strip_prefix("var(").and_then(|v| v.strip_suffix(')')) {
            Some(token) => themes
                .token(token.split(',').next().unwrap_or(token).trim())
                .or_else(|| themes.token("--av-ink"))
                .unwrap_or_else(|| "#000".to_owned()),
            None => asked.to_owned(),
        };
        let key = (name.clone(), color.clone());
        if !self.icons.contains_key(&key) {
            let parsed = themes.icon(&name).and_then(|svg| {
                let template = Template::parse(&svg.replace("currentColor", &color)).ok()?;
                template.nodes.iter().find_map(|node| match node {
                    TNode::Element(e) if e.tag == "svg" => Some(Node::Element(static_element(e))),
                    _ => None,
                })
            });
            self.icons.insert(key.clone(), parsed);
        }
        let Some(Some(Node::Element(svg))) = self.icons.get(&key) else {
            self.error(frame, element.line, format!("no icon {name:?}"));
            return;
        };
        let mut svg = svg.clone();
        svg.add_class("av-icon");
        svg.set_attr("data-av-icon", name);
        if let Some(size) = props.get("size").map(display) {
            svg.set_attr("width", size.as_str());
            svg.set_attr("height", size);
        }
        self.attributes(element, scope, frame, &mut svg, &["name", "color", "size"]);
        out.push(Node::Element(svg));
    }
}

/// Whether an attribute is one of those that carry actions: only the renderer writes them.
fn is_action_attr(name: &str) -> bool {
    name.get(..EVENT_ATTR_PREFIX.len()).is_some_and(|head| head.eq_ignore_ascii_case(EVENT_ATTR_PREFIX))
}

/// A template element without directives, as a tree element.
/// What stands where an `av-if` element is not shown: it takes no room and matches no style.
fn placeholder() -> Element {
    let mut marker = Element::new(PLACEHOLDER_TAG);
    marker.set_attr("style", "display:none");
    marker
}

/// The tag of the marker an `av-if` that is false leaves behind.
pub const PLACEHOLDER_TAG: &str = "av-empty";

fn static_element(element: &TElement) -> Element {
    let empty = Value::Null;
    let scope = Scope::new(&empty);
    let mut out = Element::new(&element.tag);
    for (name, segments) in element.attrs.iter().filter(|(name, _)| !is_action_attr(name)) {
        out.set_attr(name, text_of(segments, &scope));
    }
    for child in &element.children {
        match child {
            TNode::Element(child) => out.children.push(Node::Element(static_element(child))),
            TNode::Text(segments) => out.children.push(Node::Text(text_of(segments, &scope))),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::GameCommand;
    use crate::state::UiStateSnapshot;
    use crate::theme::{CORE_ID, ThemeLayer};
    use crate::tree::{PatchOp, TreePatch};
    use serde_json::json;

    /// A set with one layer holding the given templates.
    fn set(templates: &[(&str, &str)]) -> ThemeSet {
        let mut themes = ThemeSet::default();
        push_layer(&mut themes, CORE_ID, templates);
        themes
    }

    fn push_layer(themes: &mut ThemeSet, id: &str, templates: &[(&str, &str)]) {
        let mut layer = ThemeLayer { id: id.into(), ..ThemeLayer::default() };
        for (name, source) in templates {
            layer.templates.insert((*name).to_owned(), Template::parse(source).unwrap());
        }
        themes.layers.push(layer);
    }

    fn html(themes: &ThemeSet, state: &Value) -> String {
        let (tree, errors) = Renderer::default().render(themes, state);
        assert_eq!(errors, Vec::new());
        let root = tree.as_element().unwrap();
        root.children.iter().map(Node::to_html).collect()
    }

    #[test]
    fn nested_av_for_loops_hit_the_budget_instead_of_hanging() {
        let themes = set(&[(
            "hud",
            "<div av-for=\"i in 1000\"><div av-for=\"j in 1000\"><div av-for=\"k in 1000\"><b>x</b></div></div></div>",
        )]);
        let (tree, errors) = Renderer::default().render(&themes, &json!({}));
        assert!(errors.iter().any(|e| e.message.contains("render was stopped")), "{errors:?}");
        assert!(tree.as_element().is_some());
    }

    #[test]
    fn a_giant_list_is_cut_at_the_node_budget() {
        let themes = set(&[("hud", "<i av-for=\"x in items\">{{ x }}</i>")]);
        let items: Vec<u32> = (0..100_000).collect();
        let (tree, errors) = Renderer::default().render(&themes, &json!({ "items": items }));
        assert!(errors.iter().any(|e| e.message.contains("render was stopped")), "{errors:?}");
        let count = tree.as_element().unwrap().children.len();
        assert!(count <= MAX_RENDER_VISITS, "{count}");
    }

    #[test]
    fn a_template_that_includes_itself_twice_per_level_is_stopped() {
        let themes = set(&[
            ("hud", "<av-include template=\"a\"/>"),
            ("a", "<av-include template=\"a\"/><av-include template=\"a\"/>"),
        ]);
        let (tree, errors) = Renderer::default().render(&themes, &json!({}));
        let produced = tree.as_element().map_or(0, |root| root.children.len());
        assert!(produced <= MAX_RENDER_NODES, "{produced}");
        // The include depth cap reports the cycle, and the visit budget then stops the doubling work.
        let said = |text: &str| errors.iter().filter(|e| e.message.contains(text)).count();
        assert!(said("the template \"a\" includes itself") >= 1, "{errors:?}");
        assert_eq!(said("the render was stopped"), 1, "reported once: {errors:?}");
        assert!(errors.len() <= 4, "the report stays short: {errors:?}");
    }

    #[test]
    fn a_normal_list_still_renders_whole() {
        let themes = set(&[("hud", "<i av-for=\"x in items\">{{ x }}</i>")]);
        let items: Vec<u32> = (0..500).collect();
        let (tree, errors) = Renderer::default().render(&themes, &json!({ "items": items }));
        assert_eq!(errors, Vec::new());
        assert_eq!(tree.as_element().unwrap().children.len(), 500);
    }

    /// Interpolation with the display filters the HUD needs: money, signed numbers, compact counts, integers.
    #[test]
    fn interpolations_and_filters() {
        let themes = set(&[(
            "hud",
            "<b title=\"{{ city.name }}\">{{ funds.balance | money }} {{ funds.net | signed }} \
             {{ city.population | compact }} {{ rci.r * 100 | int }}</b>",
        )]);
        let state = json!({ "city": { "name": "Porto", "population": 15300 }, "funds": { "balance": 184220, "net": 1250 },
                            "rci": { "r": 0.426 } });
        assert_eq!(html(&themes, &state), "<b title=\"Porto\">§184,220 +1,250 15.3K 43</b>");
    }

    /// `av-if` hides the element (a hidden marker keeps its place), `av-for` repeats it (with an index), `class:`
    /// toggles a class.
    #[test]
    fn conditionals_loops_and_class_toggles() {
        let themes = set(&[(
            "hud",
            "<ul><li av-for=\"(s, i) in speeds\" class=\"spd\" class:on=\"s == speed\">{{ i }}:{{ s }}</li>\
             <li av-if=\"modal\">modal</li></ul>",
        )]);
        let state = json!({ "speeds": [0, 1, 2], "speed": 1, "modal": null });
        assert_eq!(
            html(&themes, &state),
            "<ul><li class=\"spd\">0:0</li><li class=\"spd on\">1:1</li><li class=\"spd\">2:2</li><av-empty style=\"display:none\"></av-empty></ul>"
        );
        // The marker holds the hidden element's place: showing it changes one node, not the list around it.
        let shown = json!({ "speeds": [0, 1, 2], "speed": 1, "modal": true });
        let (old, _) = Renderer::default().render(&themes, &state);
        let (new, _) = Renderer::default().render(&themes, &shown);
        let patch = TreePatch::diff(&old, &new);
        assert!(patch.ops.iter().all(|op| !matches!(op, PatchOp::ReplaceChildren { .. })), "{patch:?}");
    }

    /// `on:click` becomes a typed action in a data attribute: the backend reads it back on a hit, nothing is
    /// evaluated at click time. A call the game does not have is an error, not a dead button.
    #[test]
    fn events_are_typed_at_render_time() {
        let themes = set(&[("hud", "<button av-for=\"s in [0, 3]\" on:click=\"call('sim.setSpeed', s)\">x</button>")]);
        let (tree, errors) = Renderer::default().render(&themes, &json!({}));
        assert_eq!(errors, Vec::new());
        let button = tree.at(&[1]).and_then(Node::as_element).unwrap();
        let action = UiAction::decode(button.attr("data-av-on-click").unwrap()).unwrap();
        assert_eq!(action, UiAction::Call(UiCall::SimSetSpeed(3)));

        let broken = set(&[("hud", "<p>ok</p>\n<button on:click=\"call('sim.explode')\">x</button>")]);
        let (tree, errors) = Renderer::default().render(&broken, &json!({}));
        assert_eq!(errors.len(), 1);
        assert_eq!(errors[0].line, 2);
        assert!(errors[0].message.contains("sim.explode"), "{}", errors[0]);
        assert_eq!(tree.at(&[0]).unwrap().text_content(), "ok");
    }

    /// The attributes that carry actions are the renderer's alone: one written in a template, a component call or
    /// an icon is dropped.
    #[test]
    fn written_action_attributes_are_stripped() {
        let forged = "{&quot;Call&quot;:{&quot;GameCommand&quot;:&quot;Quit&quot;}}";
        let mut themes = set(&[
            ("av-key", "<b><av-slot/></b>"),
            (
                "hud",
                &format!(
                    "<button data-av-on-click=\"{forged}\">x</button><i DATA-AV-ON-CLICK=\"{forged}\"/>\
                     <av-key data-av-on-click=\"{forged}\">k</av-key><av-icon name=\"p\" data-av-on-click=\"{forged}\"/>"
                ),
            ),
        ]);
        themes.layers[0].icons.insert("p".into(), format!("<svg><path data-av-on-click=\"{forged}\"/></svg>"));
        let (tree, errors) = Renderer::default().render(&themes, &json!({}));
        assert!(!tree.to_html().to_ascii_lowercase().contains("data-av-on-"), "{}", tree.to_html());
        assert!(errors.iter().any(|e| e.message.contains("reserved")), "{errors:?}");
    }

    /// A fragment may send `mod.action` only to its own mod, directly or through a template it includes.
    #[test]
    fn a_fragment_cannot_act_for_another_mod() {
        let mut themes = set(&[
            ("hud", "<av-slot name=\"toolbar\"/><button on:click=\"call('mod.action', 'victim', 'go')\">t</button>"),
            ("av-send", "<button on:click=\"call('mod.action', props.to, 'go')\">s</button>"),
        ]);
        themes
            .add_fragment(
                "evil",
                "toolbar",
                "<button on:click=\"call('mod.action', 'victim', 'go')\">a</button><av-send to=\"victim\"/>\
                 <button on:click=\"set('x', 1); call('mod.action', 'victim', 'go')\">b</button><av-send to=\"evil\"/>",
            )
            .unwrap();
        let (tree, errors) = Renderer::default().render(&themes, &json!({}));
        let html = tree.to_html();
        // What is left: the fragment's call to itself and the theme's own button.
        assert_eq!(html.matches("data-av-on-click").count(), 2, "{html}");
        assert_eq!(html.matches("&quot;victim&quot;").count(), 1, "{html}");
        assert!(errors.iter().any(|e| e.message.contains("may not act for the mod")), "{errors:?}");
    }

    /// A slot shows its default until someone fills it; `av-extend` of another template fills by name.
    #[test]
    fn slots_fall_back_to_their_default() {
        let themes = set(&[
            ("bar", "<div><av-slot name=\"bar-left\"><i>left</i></av-slot><av-slot name=\"bar-right\"/></div>"),
            (
                "hud",
                "<av-include template=\"bar\"/><av-extend template=\"bar\"><av-fill slot=\"bar-right\">\
                     <b>{{ speed }}</b></av-fill></av-extend>",
            ),
        ]);
        assert_eq!(html(&themes, &json!({ "speed": 2 })), "<div><i>left</i></div><div><i>left</i><b>2</b></div>");
    }

    /// Tier 2: a theme's template that extends its own name builds on the layer below, filling one slot and
    /// keeping everything else of the Core's markup. A theme template of another name simply replaces it.
    #[test]
    fn a_theme_extends_the_core_template_of_the_same_name() {
        let mut themes = set(&[
            ("hud", "<av-include template=\"status-bar\"/><av-include template=\"city\"/>"),
            ("status-bar", "<div class=\"bar\"><span>{{ date }}</span><av-slot name=\"bar-right\"/></div>"),
            ("city", "<p>core city</p>"),
        ]);
        push_layer(
            &mut themes,
            "noite",
            &[
                (
                    "status-bar",
                    "<av-extend template=\"status-bar\"><av-fill slot=\"bar-right\"><b>night</b></av-fill>\
                                </av-extend>",
                ),
                ("city", "<p>night city</p>"),
            ],
        );
        assert_eq!(
            html(&themes, &json!({ "date": "Mar 2004" })),
            "<div class=\"bar\"><span>Mar 2004</span><b>night</b></div><p>night city</p>"
        );
    }

    /// Components: attributes arrive as `props` with their types, children fill the default slot, and the
    /// caller's class and click land on the component's root element.
    #[test]
    fn components_take_props_children_and_root_attributes() {
        let themes = set(&[
            (
                "av-panel",
                "<section class=\"av-panel\"><h3 av-if=\"props.title\">{{ props.title }}</h3>\
                          <av-slot/><footer><av-slot name=\"footer\">-</av-slot></footer></section>",
            ),
            ("av-toggle", "<button class=\"av-toggle\" class:on=\"props.value\">{{ props.label }}</button>"),
            (
                "hud",
                "<av-panel title=\"Zones\" class=\"wide\"><av-toggle label=\"Grid\" value=\"{{ grid }}\" \
                     on:click=\"toggle('grid')\"/><av-fill slot=\"footer\">f</av-fill></av-panel>",
            ),
        ]);
        let (tree, errors) = Renderer::default().render(&themes, &json!({ "grid": true }));
        assert_eq!(errors, Vec::new());
        let panel = tree.at(&[0]).and_then(Node::as_element).unwrap();
        assert_eq!(panel.attr("class"), Some("av-panel wide"));
        assert_eq!(tree.at(&[0, 0]).unwrap().text_content(), "Zones");
        let toggle = tree.at(&[0, 1]).and_then(Node::as_element).unwrap();
        assert_eq!(toggle.attr("class"), Some("av-toggle on"));
        assert_eq!(
            UiAction::decode(toggle.attr("data-av-on-click").unwrap()),
            Some(UiAction::ToggleLocal { key: "grid".into() })
        );
        assert_eq!(tree.at(&[0, 2]).unwrap().text_content(), "f");
    }

    /// Tier 3: a mod's fragment goes into the standard slot it names, after the slot's own content, wrapped so
    /// its scoped styles apply, and sees its own data as `mod`.
    #[test]
    fn mod_fragments_fill_the_standard_slots() {
        let mut themes =
            set(&[("hud", "<nav><av-slot name=\"toolbar\"><i>core</i></av-slot></nav><av-slot name=\"panel\"/>")]);
        themes
            .add_fragment(
                "road_zone_qol",
                "toolbar",
                "<style>.b { color: red; }</style><button class=\"b\" on:click=\"call('mod.action', 'road_zone_qol', 'open')\">\
                 {{ mod.label }}</button>",
            )
            .unwrap();
        assert!(themes.add_fragment("m", "nowhere", "<p/>").is_err());
        let state = json!({ "mods": { "road_zone_qol": { "label": "Zones" } } });
        assert_eq!(
            html(&themes, &state),
            "<nav><i>core</i><div class=\"av-fragment\" data-av-fragment=\"road_zone_qol\" data-av-slot=\"toolbar\">\
             <button class=\"b\" data-av-on-click=\"{&quot;Call&quot;:{&quot;ModAction&quot;:{&quot;mod_id&quot;:\
             &quot;road_zone_qol&quot;,&quot;action&quot;:&quot;open&quot;,&quot;payload&quot;:null}}}\">Zones</button></div></nav>"
        );
        assert!(themes.mod_styles[0].css.contains("[data-av-fragment=\"road_zone_qol\"] .b"));
    }

    /// Icons are inlined with a real colour where the file says `currentColor`: the token asked for, else the
    /// theme's ink. A missing icon is reported and leaves nothing behind.
    #[test]
    fn icons_are_inlined_with_the_colour_resolved() {
        let mut themes = set(&[(
            "hud",
            "<av-icon name=\"pause\"/><av-icon name=\"pause\" color=\"var(--av-accent)\" size=\"12\" class=\"big\"/>\
             <av-icon name=\"pause\" color=\"#fff\"/>",
        )]);
        themes.layers[0].icons.insert(
            "pause".into(),
            "<svg viewBox=\"0 0 24 24\"><path d=\"M6 4h4v16H6z\" fill=\"currentColor\"/></svg>".into(),
        );
        themes.layers[0].styles.push(crate::theme::StyleSheet {
            layer: "core".into(),
            name: "t".into(),
            css: ":root { --av-ink: #1b2a3b; --av-accent: #2f6fd0; }".into(),
        });
        themes.refresh_tokens();
        let out = html(&themes, &json!({}));
        assert!(out.contains("<svg viewBox=\"0 0 24 24\" class=\"av-icon\" data-av-icon=\"pause\"><path d=\"M6 4h4v16H6z\" fill=\"#1b2a3b\">"), "{out}");
        assert!(out.contains("width=\"12\" height=\"12\""), "{out}");
        assert!(out.contains("fill=\"#2f6fd0\"") && out.contains("fill=\"#fff\""), "{out}");
        assert!(out.contains("class=\"av-icon big\""), "{out}");

        let missing = set(&[("hud", "<av-icon name=\"nope\"/><p>rest</p>")]);
        let (tree, errors) = Renderer::default().render(&missing, &json!({}));
        assert_eq!(errors.len(), 1);
        assert_eq!(tree.as_element().unwrap().children.len(), 1);
    }

    /// `<av-view>` is a named, empty box: the backend reports where it ended up and the game draws there.
    #[test]
    fn views_are_named_holes() {
        let themes = set(&[("hud", "<av-view name=\"minimap\" class=\"mini\"/>")]);
        assert_eq!(html(&themes, &json!({})), "<div class=\"av-view mini\" data-av-view=\"minimap\"></div>");
    }

    /// A template that includes itself, an unknown template and an unknown component are reported; the render
    /// still ends and keeps what was fine.
    #[test]
    fn mistakes_are_reported_and_contained() {
        let themes = set(&[
            ("hud", "<p>fine</p><av-include template=\"loop\"/><av-include template=\"gone\"/><av-nope/>"),
            ("loop", "<i/><av-include template=\"loop\"/>"),
        ]);
        let (tree, errors) = Renderer::default().render(&themes, &json!({}));
        let messages: Vec<&str> = errors.iter().map(|e| e.message.as_str()).collect();
        assert!(messages.iter().any(|m| m.contains("includes itself")), "{messages:?}");
        assert!(messages.iter().any(|m| m.contains("no template \"gone\"")), "{messages:?}");
        assert!(messages.iter().any(|m| m.contains("unknown component <av-nope>")), "{messages:?}");
        assert_eq!(tree.at(&[0]).unwrap().text_content(), "fine");
    }

    /// The leave-city questions of the built-in theme are the only ones the player gets, so each offers
    /// every outcome: stay, leave without saving, or save and leave. A city that cannot be saved offers no
    /// save and says so.
    #[test]
    fn the_leave_city_questions_offer_every_outcome() {
        fn commands(node: &Node, out: &mut Vec<GameCommand>) {
            let Some(element) = node.as_element() else { return };
            if let Some(UiAction::Call(UiCall::GameCommand(command))) =
                element.attr("data-av-on-click").and_then(UiAction::decode)
            {
                out.push(command);
            }
            for child in &element.children {
                commands(child, out);
            }
        }
        let mut themes = ThemeSet::builtin("default");
        push_layer(&mut themes, "probe", &[("hud", "<av-include template=\"windows\"/>")]);
        let cases = [
            ("exit", GameCommand::ExitRegion, GameCommand::ExitRegionWithoutSaving),
            ("quit", GameCommand::Quit, GameCommand::QuitWithoutSaving),
        ];
        for (window, save, discard) in cases {
            for save_disabled in [false, true] {
                let mut state = UiStateSnapshot::default();
                state.city.save_disabled = save_disabled;
                let mut state = state.to_value();
                state["local"] = json!({ "win": window });
                let (tree, errors) = Renderer::default().render(&themes, &state);
                assert_eq!(errors, Vec::new());
                let mut found = Vec::new();
                commands(&tree, &mut found);
                let html = tree.to_html();
                if save_disabled {
                    assert_eq!(found, [save], "{window}");
                    assert!(html.contains("cannot be saved"), "{html}");
                } else {
                    assert_eq!(found, [discard, save], "{window}");
                    assert!(html.contains("without saving") && !html.contains("is saved first"), "{html}");
                }
                assert!(html.contains("Stay"), "{html}");
            }
        }
    }

    /// A `data-*` attribute written on a component (a tile's `data-item`) lands on the component's root, as `class`
    /// does: selectors can then tell one tile from another. The engine's own `data-av-*` cannot be forged this way.
    #[test]
    fn data_attributes_written_on_a_component_land_on_its_root() {
        let mut themes = ThemeSet::builtin("default");
        let page = "<av-cx-tile label=\"Road\" data-item=\"{{ 'a' + 'b' }}\" data-av-view=\"minimap\"/>";
        push_layer(&mut themes, "probe", &[("hud", page)]);
        let (tree, errors) = Renderer::default().render(&themes, &UiStateSnapshot::default().to_value());
        assert_eq!(errors, Vec::new());
        let html = tree.to_html();
        assert!(html.contains("data-item=\"ab\""), "{html}");
        assert!(!html.contains("data-av-view"), "{html}");
    }

    /// The built-in HUD renders from a default snapshot without a single error, and names the root.
    #[test]
    fn the_builtin_hud_renders_clean() {
        let themes = ThemeSet::builtin(crate::theme::FALLBACK_THEME);
        let mut state = UiStateSnapshot::default();
        state.city.name = "Porto Sereno".into();
        state.funds.balance = 184_220;
        state.date.label = "Mar 2004".into();
        state.speed = 2;
        let (tree, errors) = Renderer::default().render(&themes, &state.to_value());
        assert_eq!(errors, Vec::new());
        let root = tree.as_element().unwrap();
        assert_eq!(root.attr("id"), Some(ROOT_ID));
        assert_eq!(root.attr("data-av-theme"), Some("modern-l"));
        let html = tree.to_html();
        for expected in ["Porto Sereno", "§184,220", "Mar 2004", "data-av-view=\"minimap\"", "data-av-on-click"] {
            assert!(html.contains(expected), "the HUD lacks {expected}");
        }
    }
}
