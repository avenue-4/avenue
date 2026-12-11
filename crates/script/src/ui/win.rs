//! The window side of the UI scripts.
//!
//! LegacyControl talks to WinInterface through a handful of vtable slots
//! (Mac offsets in the comments). `Window` is not ported yet, so those calls go
//! through [`WinHost`], which the `Window` port will implement. [`WinTree`] is a
//! host that only records what the script asked for: a description tree of
//! windows, used by the tests and usable as a preview.

use framework::collections::HashSet;
use std::collections::BTreeMap;

use framework::VariantValue;

use crate::terp::Param;

/// Handle of a window created through a [`WinHost`].
pub type WinId = usize;

/// Opaque WinProcInterface handed to `SetLegacyWinProc`.
pub type WinProcRef = usize;

/// Value passed when setting a window parameter by id.
#[derive(Clone, Debug, PartialEq)]
pub enum WinProp {
    Variant(VariantValue),
    /// `VariantValue(void*, n, 0x8000)` byte buffer (resource keys).
    Bytes(Vec<u8>),
    /// The refcounted `vector<EngineString>` of the eight `comments*` strings.
    Strings(Vec<String>),
}

/// What the script layer needs from `Window` / the window manager.
pub trait WinHost {
    /// `COM()->GetClassObject(clsid, WinInterface)`.
    fn create_window(&mut self, clsid: u32) -> Option<WinId>;
    /// Sets a window parameter by id. Parameter setup uses it to store both the class ID and the interface ID.
    fn set_param(&mut self, w: WinId, id: u32, value: WinProp);
    fn set_flag(&mut self, w: WinId, mask: u32, on: bool);
    fn set_id(&mut self, w: WinId, id: u32);
    fn get_id(&self, w: WinId) -> u32;
    /// Sets the window's bounds from a rectangle, written as four ints in the form `( %d, %d, %d,
    /// %d)`.
    fn set_area(&mut self, w: WinId, rect: [i32; 4]);
    /// Moves the window to the given position.
    fn set_position(&mut self, w: WinId, x: i32, y: i32);
    /// Sets the window's size from a width and height.
    fn set_size(&mut self, w: WinId, width: i32, height: i32);
    /// Sets the window's fill color from red, green, and blue components.
    fn set_fill_color(&mut self, w: WinId, r: u8, g: u8, b: u8);
    fn set_caption(&mut self, w: WinId, caption: &str);
    /// Initializes the window.
    fn init(&mut self, w: WinId);
    /// Adds the window as a child of the given parent.
    /// With no parent, it is added to the root window.
    fn add_child(&mut self, parent: Option<WinId>, child: WinId);
    /// Raises the window to the front of its siblings. Parameter setup calls this on a control right after adding it as a child.
    fn pull_to_front(&mut self, w: WinId);
    /// Releases an owned control: removes the window from its parent, then shuts it down.
    fn remove_window(&mut self, w: WinId);
    /// QI `WinGenInterface` (1401345302).
    fn is_win_gen(&self, _w: WinId) -> bool {
        false
    }
    /// Sets the window procedure.
    fn set_win_proc(&mut self, _w: WinId, _proc_: WinProcRef) {}
    /// `InterpretPropertiesXxx(win, params, pre)` for the control IID. Per-control
    /// property interpretation belongs to the `Window` port; the default does nothing.
    fn interpret_properties(&mut self, _w: WinId, _iid: u32, _params: &[Param], _pre: bool) {}
    /// Screen size from WinMgrInterface (root window); `None` = no window manager.
    fn screen_size(&self) -> Option<(u32, u32)> {
        None
    }
    /// `LoadStringA(group, instance)`: `LText` through the UI script resource
    /// factory or the resource manager.
    fn load_string(&mut self, _group: u32, _instance: u32) -> Option<String> {
        None
    }
    /// `MacDisplay::GetNthNativeResolution(n)`.
    fn native_resolution(&self, _n: usize) -> Option<(i32, i32)> {
        None
    }
}

/// One recorded window.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct WinDesc {
    pub clsid: u32,
    pub parent: Option<WinId>,
    pub children: Vec<WinId>,
    pub id: u32,
    pub flags: u32,
    pub area: Option<[i32; 4]>,
    pub position: Option<(i32, i32)>,
    pub size: Option<(i32, i32)>,
    pub fill_color: Option<(u8, u8, u8)>,
    pub caption: Option<String>,
    pub props: BTreeMap<u32, WinProp>,
    /// `(iid, pre)` of each `InterpretProperties<iid>` call, with the params.
    pub interpreted: Vec<(u32, bool)>,
    pub params: Vec<Param>,
    pub inited: bool,
    pub pulled_to_front: bool,
    pub win_proc: Option<WinProcRef>,
    pub removed: bool,
}

/// A [`WinHost`] that builds a description tree. Windows attached "to the
/// window-manager root" are listed in [`WinTree::roots`].
#[derive(Debug, Default)]
pub struct WinTree {
    pub windows: Vec<WinDesc>,
    pub roots: Vec<WinId>,
    /// CLSIDs that `create_window` accepts (`None` = any).
    pub known_clsids: Option<HashSet<u32>>,
    pub screen: Option<(u32, u32)>,
    pub strings: BTreeMap<(u32, u32), String>,
    pub native_resolutions: Vec<(i32, i32)>,
}

impl WinTree {
    pub fn new() -> Self {
        Self::default()
    }
    /// Only the control CLSIDs of the LEGACY vocabulary are creatable.
    pub fn with_legacy_classes() -> Self {
        let mut t = Self::new();
        t.known_clsids = Some(super::legacy_control::control_classes().map(|(c, _)| c).collect());
        t
    }
    pub fn win(&self, w: WinId) -> &WinDesc {
        &self.windows[w]
    }
    /// Pre-order walk `(depth, id)` from the roots.
    pub fn walk(&self) -> Vec<(usize, WinId)> {
        fn rec(t: &WinTree, w: WinId, d: usize, out: &mut Vec<(usize, WinId)>) {
            out.push((d, w));
            for &c in &t.windows[w].children {
                rec(t, c, d + 1, out);
            }
        }
        let mut out = Vec::new();
        for &r in &self.roots {
            rec(self, r, 0, &mut out);
        }
        out
    }
}

impl WinHost for WinTree {
    fn create_window(&mut self, clsid: u32) -> Option<WinId> {
        if let Some(k) = &self.known_clsids
            && !k.contains(&clsid)
        {
            return None;
        }
        self.windows.push(WinDesc { clsid, ..Default::default() });
        Some(self.windows.len() - 1)
    }
    fn set_param(&mut self, w: WinId, id: u32, value: WinProp) {
        self.windows[w].props.insert(id, value);
    }
    fn set_flag(&mut self, w: WinId, mask: u32, on: bool) {
        let f = &mut self.windows[w].flags;
        if on { *f |= mask } else { *f &= !mask }
    }
    fn set_id(&mut self, w: WinId, id: u32) {
        self.windows[w].id = id;
    }
    fn get_id(&self, w: WinId) -> u32 {
        self.windows[w].id
    }
    fn set_area(&mut self, w: WinId, rect: [i32; 4]) {
        self.windows[w].area = Some(rect);
    }
    fn set_position(&mut self, w: WinId, x: i32, y: i32) {
        self.windows[w].position = Some((x, y));
    }
    fn set_size(&mut self, w: WinId, width: i32, height: i32) {
        self.windows[w].size = Some((width, height));
    }
    fn set_fill_color(&mut self, w: WinId, r: u8, g: u8, b: u8) {
        self.windows[w].fill_color = Some((r, g, b));
    }
    fn set_caption(&mut self, w: WinId, caption: &str) {
        self.windows[w].caption = Some(caption.to_owned());
    }
    fn init(&mut self, w: WinId) {
        self.windows[w].inited = true;
    }
    fn add_child(&mut self, parent: Option<WinId>, child: WinId) {
        self.windows[child].parent = parent;
        match parent {
            Some(p) => self.windows[p].children.push(child),
            None => self.roots.push(child),
        }
    }
    fn pull_to_front(&mut self, w: WinId) {
        self.windows[w].pulled_to_front = true;
    }
    fn remove_window(&mut self, w: WinId) {
        match self.windows[w].parent {
            Some(p) => self.windows[p].children.retain(|&c| c != w),
            None => self.roots.retain(|&c| c != w),
        }
        self.windows[w].removed = true;
    }
    fn is_win_gen(&self, w: WinId) -> bool {
        self.windows[w].clsid == crate::ids::CLSID_SC3WINGEN
    }
    fn set_win_proc(&mut self, w: WinId, proc_: WinProcRef) {
        self.windows[w].win_proc = Some(proc_);
    }
    fn interpret_properties(&mut self, w: WinId, iid: u32, params: &[Param], pre: bool) {
        let d = &mut self.windows[w];
        d.interpreted.push((iid, pre));
        if d.params.is_empty() {
            d.params = params.to_vec();
        }
    }
    fn screen_size(&self) -> Option<(u32, u32)> {
        self.screen
    }
    fn load_string(&mut self, group: u32, instance: u32) -> Option<String> {
        self.strings.get(&(group, instance)).cloned()
    }
    fn native_resolution(&self, n: usize) -> Option<(i32, i32)> {
        self.native_resolutions.get(n).copied()
    }
}
