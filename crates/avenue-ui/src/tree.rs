//! The abstract UI tree the templates produce, and the patches between two renders of it.
//!
//! A backend never sees templates or state: it gets a [`TreePatch`] and applies it to its own document. A node is
//! addressed by its path, the child indices from the root.

use std::fmt::Write as _;

/// One node of the rendered tree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Node {
    Element(Element),
    Text(String),
}

/// An element: its tag, its attributes in source order, its children.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Element {
    pub tag: String,
    pub attrs: Vec<(String, String)>,
    pub children: Vec<Node>,
}

impl Element {
    #[must_use]
    pub fn new(tag: &str) -> Element {
        Element { tag: tag.to_owned(), attrs: Vec::new(), children: Vec::new() }
    }

    #[must_use]
    pub fn attr(&self, name: &str) -> Option<&str> {
        self.attrs.iter().find(|(n, _)| n == name).map(|(_, v)| v.as_str())
    }

    /// Sets an attribute, keeping its place when it exists.
    pub fn set_attr(&mut self, name: &str, value: impl Into<String>) {
        let value = value.into();
        match self.attrs.iter_mut().find(|(n, _)| n == name) {
            Some(slot) => slot.1 = value,
            None => self.attrs.push((name.to_owned(), value)),
        }
    }

    /// Adds a class name unless it is there.
    pub fn add_class(&mut self, class: &str) {
        let current = self.attr("class").unwrap_or_default();
        if current.split_ascii_whitespace().any(|c| c == class) {
            return;
        }
        let joined = if current.is_empty() { class.to_owned() } else { format!("{current} {class}") };
        self.set_attr("class", joined);
    }
}

/// Elements that never have children or a closing tag.
const VOID: [&str; 8] = ["br", "hr", "img", "input", "meta", "link", "source", "wbr"];

/// Whether `tag` is a void HTML element.
#[must_use]
pub fn is_void(tag: &str) -> bool {
    VOID.contains(&tag)
}

fn escape(text: &str, quotes: bool, out: &mut String) {
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' if quotes => out.push_str("&quot;"),
            c => out.push(c),
        }
    }
}

impl Node {
    #[must_use]
    pub fn as_element(&self) -> Option<&Element> {
        match self {
            Node::Element(e) => Some(e),
            Node::Text(_) => None,
        }
    }

    /// The node as HTML.
    #[must_use]
    pub fn to_html(&self) -> String {
        let mut out = String::new();
        self.write_html(&mut out);
        out
    }

    fn write_html(&self, out: &mut String) {
        match self {
            Node::Text(text) => escape(text, false, out),
            Node::Element(e) => {
                let _ = write!(out, "<{}", e.tag);
                for (name, value) in &e.attrs {
                    let _ = write!(out, " {name}=\"");
                    escape(value, true, out);
                    out.push('"');
                }
                out.push('>');
                if is_void(&e.tag) {
                    return;
                }
                for child in &e.children {
                    child.write_html(out);
                }
                let _ = write!(out, "</{}>", e.tag);
            }
        }
    }

    /// All the text under the node, in order.
    #[must_use]
    pub fn text_content(&self) -> String {
        let mut out = String::new();
        self.collect_text(&mut out);
        out
    }

    fn collect_text(&self, out: &mut String) {
        match self {
            Node::Text(text) => out.push_str(text),
            Node::Element(e) => e.children.iter().for_each(|c| c.collect_text(out)),
        }
    }

    /// The node at `path` under this one.
    #[must_use]
    pub fn at(&self, path: &[usize]) -> Option<&Node> {
        let Some((first, rest)) = path.split_first() else { return Some(self) };
        self.as_element()?.children.get(*first)?.at(rest)
    }
}

/// One change of the tree. Paths are child indices from the root element.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PatchOp {
    /// The whole tree is new (the first render, or the root's tag changed).
    Replace(Node),
    SetText {
        path: Vec<usize>,
        text: String,
    },
    SetAttr {
        path: Vec<usize>,
        name: String,
        value: String,
    },
    RemoveAttr {
        path: Vec<usize>,
        name: String,
    },
    /// A new child goes in at `index` of the element at `path`; the children from there on move up by one.
    InsertChild {
        path: Vec<usize>,
        index: usize,
        node: Node,
    },
    /// The child at `index` of the element at `path` goes away; the children after it move down by one.
    RemoveChild {
        path: Vec<usize>,
        index: usize,
    },
    /// The element's children are replaced as a whole. A diff no longer makes this (it swaps single children), but a
    /// backend must still apply it.
    ReplaceChildren {
        path: Vec<usize>,
        children: Vec<Node>,
    },
}

/// The changes between two renders, in document order.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TreePatch {
    pub ops: Vec<PatchOp>,
}

impl TreePatch {
    /// The patch that builds `tree` from nothing.
    #[must_use]
    pub fn full(tree: &Node) -> TreePatch {
        TreePatch { ops: vec![PatchOp::Replace(tree.clone())] }
    }

    /// What turns `old` into `new`.
    #[must_use]
    pub fn diff(old: &Node, new: &Node) -> TreePatch {
        let mut patch = TreePatch::default();
        if same_shape(old, new) {
            diff_node(old, new, &mut Vec::new(), &mut patch.ops);
        } else {
            patch.ops.push(PatchOp::Replace(new.clone()));
        }
        patch
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.ops.is_empty()
    }

    /// Applies the patch to a tree: what a backend does to its document, on the abstract tree.
    pub fn apply(&self, tree: &mut Node) {
        for op in &self.ops {
            match op {
                PatchOp::Replace(node) => *tree = node.clone(),
                PatchOp::SetText { path, text } => {
                    if let Some(Node::Text(t)) = at_mut(tree, path) {
                        t.clone_from(text);
                    }
                }
                PatchOp::SetAttr { path, name, value } => {
                    if let Some(Node::Element(e)) = at_mut(tree, path) {
                        e.set_attr(name, value.clone());
                    }
                }
                PatchOp::RemoveAttr { path, name } => {
                    if let Some(Node::Element(e)) = at_mut(tree, path) {
                        e.attrs.retain(|(n, _)| n != name);
                    }
                }
                PatchOp::InsertChild { path, index, node } => {
                    if let Some(Node::Element(e)) = at_mut(tree, path) {
                        let index = (*index).min(e.children.len());
                        e.children.insert(index, node.clone());
                    }
                }
                PatchOp::RemoveChild { path, index } => {
                    if let Some(Node::Element(e)) = at_mut(tree, path)
                        && *index < e.children.len()
                    {
                        e.children.remove(*index);
                    }
                }
                PatchOp::ReplaceChildren { path, children } => {
                    if let Some(Node::Element(e)) = at_mut(tree, path) {
                        e.children.clone_from(children);
                    }
                }
            }
        }
    }
}

fn at_mut<'a>(node: &'a mut Node, path: &[usize]) -> Option<&'a mut Node> {
    let Some((first, rest)) = path.split_first() else { return Some(node) };
    match node {
        Node::Element(e) => at_mut(e.children.get_mut(*first)?, rest),
        Node::Text(_) => None,
    }
}

/// Whether one node can be patched into the other in place: two texts, or two elements of the same tag.
fn same_shape(a: &Node, b: &Node) -> bool {
    match (a, b) {
        (Node::Text(_), Node::Text(_)) => true,
        (Node::Element(x), Node::Element(y)) => x.tag == y.tag,
        _ => false,
    }
}

/// An inline picture is one unit for a backend (it is rasterised as a whole): a change inside replaces it.
fn atomic(e: &Element) -> bool {
    e.tag == "svg"
}

fn diff_node(old: &Node, new: &Node, path: &mut Vec<usize>, ops: &mut Vec<PatchOp>) {
    match (old, new) {
        (Node::Text(a), Node::Text(b)) => {
            if a != b {
                ops.push(PatchOp::SetText { path: path.clone(), text: b.clone() });
            }
        }
        (Node::Element(a), Node::Element(b)) => {
            for (name, value) in &b.attrs {
                if a.attr(name) != Some(value.as_str()) {
                    ops.push(PatchOp::SetAttr { path: path.clone(), name: name.clone(), value: value.clone() });
                }
            }
            for (name, _) in &a.attrs {
                if b.attr(name).is_none() {
                    ops.push(PatchOp::RemoveAttr { path: path.clone(), name: name.clone() });
                }
            }
            // The children both trees have are patched in place; one that cannot be (another tag, or a picture that
            // changed) is swapped alone, so its siblings keep their document nodes. A longer or shorter list grows
            // or loses its tail.
            let common = a.children.len().min(b.children.len());
            for (i, (x, y)) in a.children.iter().zip(&b.children).enumerate() {
                // The cheap test first: an inline picture is only compared when there is one.
                if same_shape(x, y) && !(x.as_element().is_some_and(atomic) && x != y) {
                    path.push(i);
                    diff_node(x, y, path, ops);
                    path.pop();
                } else {
                    ops.push(PatchOp::RemoveChild { path: path.clone(), index: i });
                    ops.push(PatchOp::InsertChild { path: path.clone(), index: i, node: y.clone() });
                }
            }
            for index in (common..a.children.len()).rev() {
                ops.push(PatchOp::RemoveChild { path: path.clone(), index });
            }
            for (index, node) in b.children.iter().enumerate().skip(common) {
                ops.push(PatchOp::InsertChild { path: path.clone(), index, node: node.clone() });
            }
        }
        _ => unreachable!("the caller checked the shapes"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn el(tag: &str, attrs: &[(&str, &str)], children: Vec<Node>) -> Node {
        Node::Element(Element {
            tag: tag.to_owned(),
            attrs: attrs.iter().map(|(n, v)| ((*n).to_owned(), (*v).to_owned())).collect(),
            children,
        })
    }

    fn text(t: &str) -> Node {
        Node::Text(t.to_owned())
    }

    /// The funds label changes every month while the rest of the HUD does not: the patch must be one text change,
    /// so the backend restyles and repaints as little as possible.
    #[test]
    fn a_changed_label_is_one_text_op() {
        let old = el("div", &[], vec![el("b", &[("class", "num")], vec![text("\u{a7}100")]), el("i", &[], vec![])]);
        let new = el("div", &[], vec![el("b", &[("class", "num")], vec![text("\u{a7}250")]), el("i", &[], vec![])]);
        let patch = TreePatch::diff(&old, &new);
        assert_eq!(patch.ops, vec![PatchOp::SetText { path: vec![0, 0], text: "\u{a7}250".into() }]);
    }

    /// Pressing a speed button moves the `on` class from one button to another: attribute changes only.
    #[test]
    fn attributes_are_set_and_removed_in_place() {
        let old = el("div", &[], vec![el("button", &[("class", "spd on"), ("disabled", "")], vec![])]);
        let new = el("div", &[], vec![el("button", &[("class", "spd"), ("title", "Pause")], vec![])]);
        let patch = TreePatch::diff(&old, &new);
        assert_eq!(
            patch.ops,
            vec![
                PatchOp::SetAttr { path: vec![0], name: "class".into(), value: "spd".into() },
                PatchOp::SetAttr { path: vec![0], name: "title".into(), value: "Pause".into() },
                PatchOp::RemoveAttr { path: vec![0], name: "disabled".into() },
            ]
        );
    }

    /// A list that grew (a new toast, a new news line) inserts its new children and touches nothing else: the
    /// children that were there keep their document nodes.
    #[test]
    fn a_list_that_changes_length_inserts_and_removes_children() {
        let old = el("div", &[], vec![el("ul", &[], vec![el("li", &[], vec![text("a")])]), text("tail")]);
        let new = el(
            "div",
            &[],
            vec![el("ul", &[], vec![el("li", &[], vec![text("a")]), el("li", &[], vec![text("b")])]), text("tail")],
        );
        let patch = TreePatch::diff(&old, &new);
        assert_eq!(
            patch.ops,
            vec![PatchOp::InsertChild { path: vec![0], index: 1, node: el("li", &[], vec![text("b")]) }]
        );
        let mut tree = old.clone();
        patch.apply(&mut tree);
        assert_eq!(tree, new);

        let back = TreePatch::diff(&new, &old);
        assert_eq!(back.ops, vec![PatchOp::RemoveChild { path: vec![0], index: 1 }]);
        let mut tree = new.clone();
        back.apply(&mut tree);
        assert_eq!(tree, old);
    }

    /// A list that grows and also changes its first item patches the item in place and appends the rest.
    #[test]
    fn a_growing_list_still_patches_the_items_it_keeps() {
        let old = el("ul", &[], vec![el("li", &[], vec![text("a")])]);
        let new = el("ul", &[], vec![el("li", &[], vec![text("A")]), el("li", &[], vec![text("b")]), text("c")]);
        let patch = TreePatch::diff(&old, &new);
        assert_eq!(patch.ops.len(), 3);
        assert!(matches!(&patch.ops[0], PatchOp::SetText { path, .. } if path == &[0, 0]));
        let mut tree = old.clone();
        patch.apply(&mut tree);
        assert_eq!(tree, new);
    }

    /// Whatever the change, applying the patch to the old tree must give exactly the new tree: this is the
    /// contract a backend relies on.
    #[test]
    fn applying_a_diff_gives_the_new_tree() {
        let old = el(
            "div",
            &[("id", "hud")],
            vec![
                el("span", &[("class", "a")], vec![text("one")]),
                text("two"),
                el("svg", &[], vec![el("path", &[("d", "M0 0")], vec![])]),
            ],
        );
        let new = el(
            "div",
            &[("id", "hud"), ("class", "open")],
            vec![
                el("span", &[], vec![text("uno"), el("b", &[], vec![])]),
                text("dos"),
                el("svg", &[], vec![el("path", &[("d", "M1 1")], vec![])]),
            ],
        );
        let patch = TreePatch::diff(&old, &new);
        let mut tree = old.clone();
        patch.apply(&mut tree);
        assert_eq!(tree, new);
        // The picture changed inside: it is replaced as a unit, not patched.
        assert!(patch.ops.iter().any(|op| matches!(op, PatchOp::RemoveChild { path, index: 2 } if path.is_empty())));
        assert!(patch.ops.iter().any(|op| matches!(op, PatchOp::InsertChild { index: 2, .. })));
    }

    /// No change, no work: the common frame.
    #[test]
    fn equal_trees_give_an_empty_patch() {
        let tree = el("div", &[("class", "x")], vec![text("same")]);
        assert!(TreePatch::diff(&tree, &tree.clone()).is_empty());
    }

    /// Text and attribute values come from the game and from mods: they must not be able to open a tag.
    #[test]
    fn html_output_escapes_text_and_attributes() {
        let node = el("p", &[("title", "a \"b\" <c>")], vec![text("1 < 2 & 3"), el("br", &[], vec![])]);
        assert_eq!(node.to_html(), "<p title=\"a &quot;b&quot; &lt;c&gt;\">1 &lt; 2 &amp; 3<br></p>");
    }
}
