//! The in-game UI inspector. It is only reachable when the `Tools` director is loaded (`kShowFps`) and the `Spy` option is on the command line. When both hold, a hot-key filter is installed on the window manager at startup, and the hot key opens a "`GZSpy`++" frame with the window tree, a property sheet and a message log.
//! Every piece of it is `Window` UI. This module keeps what is independent of `Window`: the hot-key test, the interface table used to name windows, the text formats, the property names, and the tree walk (generic over [`SpyWindow`]).
//! **Pending (Window):** implement [`SpyWindow`] for the `Window` window interface, install a message filter on the window manager that calls [`is_spy_hotkey`], and build the frame (a generic window created from [`CLSID_WIN_GEN`], flags [`SPY_FRAME_FLAGS`], ID [`SPY_WINDOW_ID`], property [`SPY_OWN_WINDOW_PROPERTY`] = true), its tree view fed by [`build_window_tree`], the property list ([`SPY_PROPERTY_ITEMS`]) and the finder (full-screen capture window, outline [`SPY_FINDER_RGB`] 2 px).

use crate::ids::*;

/// Lists (interface ID, name) pairs in a fixed order. A window is named after the first interface ID it answers to in the interface lookup.
// const initialiser: `as` is the only conversion available in a const context
#[allow(clippy::cast_sign_loss)]
pub const SPY_INTERFACE_LIST: [(u32, &str); 30] = [
    ((-1054021101i32) as u32, "BMP"),
    (34832, "Btn"),
    ((-2002732038i32) as u32, "ColorPicker"),
    (1093461142, "Combo"),
    (583199519, "CtrlMgr"),
    (1737301636, "Custom"),
    (1534702688, "DebugMenuService"),
    ((-1053927454i32) as u32, "Dlg"),
    (983903844, "FileBrowser"),
    ((-1028675729i32) as u32, "FlatRect"),
    ((-1590472264i32) as u32, "Folders"),
    (1401345302, "Gen"),
    (935880452, "GenTitleBar"),
    ((-626607682i32) as u32, "Grid"),
    (557014105, "LineInput"),
    (1093805099, "ListBox"),
    ((-1590465344i32) as u32, "OptGrp"),
    ((-486283858i32) as u32, "Outline"),
    (447564362, "PieMenu"),
    (1725984535, "PieMenuOwnerDraw"),
    (1630689837, "Scrollbar"),
    (556945927, "Slider"),
    (1630331075, "Spinner"),
    (556588063, "Text"),
    (588913751, "TextEdit"),
    (53414716, "TextTicker"),
    (583012557, "ToolTipMgr"),
    (583012559, "ToolTip"),
    (988330706, "TreeView"),
    (1446320048, "ProcResView"),
];

/// Name used when no interface in the list matches.
pub const SPY_UNKNOWN_INTERFACE: &str = "unknown";

/// Frame captions.
pub const SPY_CAPTION: &str = "GZSpy++";
pub const SPY_CAPTION_INTERRUPT: &str = "GZSpy++ [interrupt]";

/// Rows of the property sheet, in display order.
pub const SPY_PROPERTY_ITEMS: [&str; 20] = [
    "Address",
    "ID",
    "RelPos",
    "AbsPos",
    "Size",
    "NotifyTgt",
    "Visible",
    "Enabled",
    "Moveable",
    "Sizeable",
    "PBuff",
    "PBuffTrans",
    "PBuffErase",
    "MouseTrans",
    "PBuffVid",
    "IgnoreMouse",
    "FadeEffects",
    "DelayedPlot",
    "AcceptFocus",
    "AlphaBlend",
];

/// Column titles of the message log, not of the property sheet.
pub const SPY_MESSAGE_COLUMNS: [&str; 3] = ["#", "Type", "Data"];

/// `getInterfaceFromWin`: first entry of [`SPY_INTERFACE_LIST`] the window supports.
pub fn interface_name(supports: impl Fn(u32) -> bool) -> &'static str {
    SPY_INTERFACE_LIST.iter().find(|(iid, _)| supports(*iid)).map_or(SPY_UNKNOWN_INTERFACE, |(_, n)| *n)
}

/// Hot-key trigger: message type 26, sub-type 5, modifier bit 0 set, and `(key | 0x10) == 19` (key 0x03 or 0x13). Operand widths match the native encoding: the type is a 32-bit compare, sub-type and key are 64-bit, and the modifier test reads one byte.
pub fn is_spy_hotkey(msg_type: u32, sub_type: u64, key: u64, modifiers: u8) -> bool {
    msg_type == SPY_HOTKEY_MSG_TYPE
        && sub_type == u64::from(SPY_HOTKEY_MSG_SUBTYPE)
        && modifiers & 1 != 0
        && (key | 0x10) == u64::from(SPY_HOTKEY_CODE)
}

/// `%-.16s`: at most 16 bytes of the caption.
fn caption16(s: &str) -> &str {
    let mut end = s.len().min(16);
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

/// Tree row: `"%08lx [%s] \"%-.16s\""` (ID, interface name, caption).
pub fn format_tree_line(id: u32, interface: &str, caption: &str) -> String {
    format!("{id:08x} [{interface}] \"{}\"", caption16(caption))
}

/// Which status line of `updateTree`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpyStatus {
    Mouse,
    Keyboard,
    Capture,
}

/// `"Mouse: %p (ID:%08x) [%s] \"%-.16s\""` and its Keyboard/Capture siblings;
/// `None` window gives `"Keyboard: none"` / `"Capture: none"`. The mouse line
/// falls back to the main window; with neither, `updateTree` skips the
/// `Sprintf` and sets the still empty string, so it has no "none" text.
pub fn format_status_line(which: SpyStatus, window: Option<(usize, u32, &str, &str)>) -> String {
    let label = match which {
        SpyStatus::Mouse => "Mouse",
        SpyStatus::Keyboard => "Keyboard",
        SpyStatus::Capture => "Capture",
    };
    match window {
        Some((addr, id, iface, caption)) => {
            format!("{label}: {addr:#x} (ID:{id:08x}) [{iface}] \"{}\"", caption16(caption))
        }
        None if which == SpyStatus::Mouse => String::new(),
        None => format!("{label}: none"),
    }
}

/// What the tree walk needs from a window.
pub trait SpyWindow: Sized {
    fn id(&self) -> u32;
    fn caption(&self) -> String;
    fn supports_interface(&self, iid: u32) -> bool;
    /// The spy marks its own windows.
    fn has_property(&self, property: u32) -> bool;
    /// Children as enumerated by `children`.
    fn children(&self) -> Vec<Self>;
    /// Identity (pointer compare in the original).
    fn same_window(&self, other: &Self) -> bool;
}

/// One node of the spy tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpyNode {
    pub id: u32,
    pub label: String,
    pub children: Vec<SpyNode>,
}

/// `windowTallyCallback` over the whole tree below `root`: skips `exclude`
/// (the spy's own frame) and any window carrying [`SPY_OWN_WINDOW_PROPERTY`],
/// together with their subtrees.
pub fn build_window_tree<W: SpyWindow>(root: &W, exclude: Option<&W>) -> Option<SpyNode> {
    if exclude.is_some_and(|e| e.same_window(root)) || root.has_property(SPY_OWN_WINDOW_PROPERTY) {
        return None;
    }
    let label = format_tree_line(root.id(), interface_name(|iid| root.supports_interface(iid)), &root.caption());
    let children = root.children().iter().filter_map(|c| build_window_tree(c, exclude)).collect();
    Some(SpyNode { id: root.id(), label, children })
}

#[cfg(test)]
mod tests;
