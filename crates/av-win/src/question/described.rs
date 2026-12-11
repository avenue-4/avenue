//! A dialog's UI script run without windows: the script layer records what it would create ([`WinTree`]), and the
//! record becomes the dialog's [`Layout`].

use script::ui::win::WinProcRef;
use script::ui::{WinHost, WinId, WinProp, WinTree};

use super::{Item, ItemKind, Layout};
use crate::controls::r#gen::prop as gen_prop;
use crate::ids;
use crate::script_host::StringLoader;
use crate::script_props::{ScriptParam, get_property_u32};

/// Common script properties: shown and enabled (`winflag_visible`, `winflag_enabled`).
const PROP_VISIBLE: u32 = 0xf01a;
const PROP_ENABLED: u32 = 0xf01b;
/// A button's `style`, and the styles that make it a check box (`checkbox`, `radiobtn`, `radiocheck`).
const PROP_BUTTON_STYLE: u32 = 0xf005;
const CHECK_STYLES: [u32; 3] = [0xa0e, 0xa0f, 0xa1b];

/// A [`WinHost`] that records the windows a script asks for, with its strings loaded by the caller's loader.
pub struct DescribeHost {
    pub tree: WinTree,
    strings: StringLoader,
}

impl DescribeHost {
    /// A recording host whose captions from resources come from `strings`.
    #[must_use]
    pub fn new(strings: StringLoader) -> DescribeHost {
        DescribeHost { tree: WinTree::new(), strings }
    }
}

impl WinHost for DescribeHost {
    fn create_window(&mut self, clsid: u32) -> Option<WinId> {
        self.tree.create_window(clsid)
    }
    fn set_param(&mut self, w: WinId, id: u32, value: WinProp) {
        self.tree.set_param(w, id, value);
    }
    fn set_flag(&mut self, w: WinId, mask: u32, on: bool) {
        self.tree.set_flag(w, mask, on);
    }
    fn set_id(&mut self, w: WinId, id: u32) {
        self.tree.set_id(w, id);
    }
    fn get_id(&self, w: WinId) -> u32 {
        self.tree.get_id(w)
    }
    fn set_area(&mut self, w: WinId, rect: [i32; 4]) {
        self.tree.set_area(w, rect);
    }
    fn set_position(&mut self, w: WinId, x: i32, y: i32) {
        self.tree.set_position(w, x, y);
    }
    fn set_size(&mut self, w: WinId, width: i32, height: i32) {
        self.tree.set_size(w, width, height);
    }
    fn set_fill_color(&mut self, w: WinId, r: u8, g: u8, b: u8) {
        self.tree.set_fill_color(w, r, g, b);
    }
    fn set_caption(&mut self, w: WinId, caption: &str) {
        self.tree.set_caption(w, caption);
    }
    fn init(&mut self, w: WinId) {
        self.tree.init(w);
    }
    fn add_child(&mut self, parent: Option<WinId>, child: WinId) {
        self.tree.add_child(parent, child);
    }
    fn pull_to_front(&mut self, w: WinId) {
        self.tree.pull_to_front(w);
    }
    fn remove_window(&mut self, w: WinId) {
        self.tree.remove_window(w);
    }
    fn is_win_gen(&self, w: WinId) -> bool {
        self.tree.is_win_gen(w)
    }
    fn set_win_proc(&mut self, w: WinId, proc_: WinProcRef) {
        self.tree.set_win_proc(w, proc_);
    }
    fn interpret_properties(&mut self, w: WinId, iid: u32, params: &[ScriptParam], pre: bool) {
        self.tree.interpret_properties(w, iid, params, pre);
    }
    fn screen_size(&self) -> Option<(u32, u32)> {
        self.tree.screen_size()
    }
    fn load_string(&mut self, group: u32, instance: u32) -> Option<String> {
        (self.strings)(group, instance)
    }
}

/// The layout of the window `root` of a recorded script: its shown texts, check boxes and enabled push buttons, at
/// their places in the window, and whether the window closes on Escape (a general window's `defaultkeys`, on unless
/// the script turns it off).
#[must_use]
pub fn layout_of(tree: &WinTree, root: WinId) -> Layout {
    let desc = tree.win(root);
    let default_keys = desc.clsid == ids::CLSID_GZWIN_GEN
        && get_property_u32(&desc.params, gen_prop::DEFAULT_KEYS).is_none_or(|v| v != 0);
    let mut layout = Layout { caption: desc.caption.clone().unwrap_or_default(), default_keys, items: Vec::new() };
    collect(tree, root, (0, 0), &mut layout.items);
    layout
}

/// The area a recorded window was given, relative to its parent.
fn area_of(tree: &WinTree, w: WinId) -> [i32; 4] {
    let d = tree.win(w);
    d.area.unwrap_or_else(|| {
        let (x, y) = d.position.unwrap_or_default();
        let (width, height) = d.size.unwrap_or_default();
        [x, y, x + width, y + height]
    })
}

fn collect(tree: &WinTree, parent: WinId, origin: (i32, i32), out: &mut Vec<Item>) {
    for &w in &tree.win(parent).children {
        let d = tree.win(w);
        if d.removed || get_property_u32(&d.params, PROP_VISIBLE) == Some(0) {
            continue;
        }
        let [l, t, r, b] = area_of(tree, w);
        let area = [l + origin.0, t + origin.1, r + origin.0, b + origin.1];
        let caption = d.caption.clone().unwrap_or_default();
        let enabled = get_property_u32(&d.params, PROP_ENABLED) != Some(0);
        let kind = match d.clsid {
            ids::CLSID_GZWIN_TEXT => Some(ItemKind::Text),
            ids::CLSID_GZWIN_BTN => {
                let style = get_property_u32(&d.params, PROP_BUTTON_STYLE).unwrap_or(0);
                if CHECK_STYLES.contains(&style) { Some(ItemKind::Check) } else { enabled.then_some(ItemKind::Button) }
            }
            _ => None,
        };
        if let Some(kind) = kind {
            out.push(Item { kind, id: d.id, caption, area });
        }
        collect(tree, w, (area[0], area[1]), out);
    }
}

#[cfg(test)]
mod tests {
    use framework::VariantValue;
    use script::ui::WinHost;

    use super::*;

    fn add(t: &mut DescribeHost, parent: Option<WinId>, clsid: u32, id: u32, area: [i32; 4]) -> WinId {
        let w = t.create_window(clsid).unwrap();
        t.set_id(w, id);
        t.set_area(w, area);
        t.add_child(parent, w);
        w
    }

    /// A recorded script becomes the layout a question is made of: texts and buttons at their places in the dialog,
    /// a radio-check button as a check box, hidden and disabled controls left out, captions from resources loaded
    /// by the caller's loader, and Escape closing a general window unless its script says `defaultkeys=no`.
    #[test]
    fn a_recorded_script_becomes_a_layout() {
        let mut t = DescribeHost::new(Box::new(|g, i| (g == 1 && i == 2).then(|| "Reconcile Now".to_owned())));
        let root = add(&mut t, None, ids::CLSID_GZWIN_GEN, 100, [131, 62, 488, 244]);
        let frame = add(&mut t, Some(root), 0x1234, 0, [18, 11, 338, 141]);
        let text = add(&mut t, Some(frame), ids::CLSID_GZWIN_TEXT, 1, [1, 12, 321, 77]);
        t.set_caption(text, "The edges differ.");
        let check = add(&mut t, Some(frame), ids::CLSID_GZWIN_BTN, 7, [9, 80, 25, 96]);
        t.interpret_properties(check, 0, &[(PROP_BUTTON_STYLE, Some(VariantValue::Uint32(0xa1b)))], true);
        let ok = add(&mut t, Some(root), ids::CLSID_GZWIN_BTN, 10, [9, 144, 189, 174]);
        let caption = t.load_string(1, 2).unwrap();
        t.set_caption(ok, &caption);
        let hidden = add(&mut t, Some(root), ids::CLSID_GZWIN_BTN, 11, [0, 0, 10, 10]);
        t.set_caption(hidden, "Hidden");
        t.interpret_properties(hidden, 0, &[(PROP_VISIBLE, Some(VariantValue::Uint32(0)))], true);
        let off = add(&mut t, Some(root), ids::CLSID_GZWIN_BTN, 12, [0, 0, 10, 10]);
        t.set_caption(off, "Disabled");
        t.interpret_properties(off, 0, &[(PROP_ENABLED, Some(VariantValue::Uint32(0)))], true);
        let layout = layout_of(&t.tree, root);
        assert!(layout.default_keys);
        assert_eq!(
            layout.items,
            [
                Item { kind: ItemKind::Text, id: 1, caption: "The edges differ.".into(), area: [19, 23, 339, 88] },
                Item { kind: ItemKind::Check, id: 7, caption: String::new(), area: [27, 91, 43, 107] },
                Item { kind: ItemKind::Button, id: 10, caption: "Reconcile Now".into(), area: [9, 144, 189, 174] },
            ]
        );
        t.interpret_properties(root, 0, &[(gen_prop::DEFAULT_KEYS, Some(VariantValue::Uint32(0)))], true);
        assert!(!layout_of(&t.tree, root).default_keys);
    }
}
