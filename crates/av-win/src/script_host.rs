//! The window side of the UI scripts: `script::ui::WinHost` (the window methods the UI controls
//! call) implemented on real `Window` windows.
//! Method mapping (`Window` window methods, see `win.rs`): create = COM
//! GetClassObject(clsid, the window interface); `SetParam`; `SetFlag`;
//! `SetID` / `GetID`; SetArea(a rectangle); `SetPosition` is `WinMoveTo`;
//! `SetSize`; SetFillColor(r, g, b); `SetCaption`; Init; `ChildAdd` (or the window
//! manager's main window); `PullToFront`; removal is `GetParentWin` → `ChildRemove`
//! then Shutdown.

use framework::collections::HashMap;
use std::rc::Rc;

use framework::VariantValue;
use script::ui::win::WinProcRef;
use script::ui::{WinHost, WinId, WinProp};

use crate::ids;
use crate::services;
use crate::win::{WinProcInterface, WinRef};

/// Loads an `LText` string by (group, instance).
pub type StringLoader = Box<dyn Fn(u32, u32) -> Option<String>>;

/// A `WinHost` that creates and drives `Window` windows.
#[derive(Default)]
pub struct WinScriptHost {
    windows: Vec<Option<WinRef>>,
    win_procs: HashMap<WinProcRef, Rc<dyn WinProcInterface>>,
    pub strings: Option<StringLoader>,
    pub native_resolutions: Vec<(i32, i32)>,
    /// CLSIDs that `create_window` could not build (for diagnostics).
    pub missing_classes: Vec<u32>,
}

impl WinScriptHost {
    pub fn new() -> Self {
        Self::default()
    }

    /// The window behind a script `WinId`.
    pub fn window(&self, w: WinId) -> Option<&WinRef> {
        self.windows.get(w).and_then(|x| x.as_ref())
    }

    /// Takes an existing window (a parent the caller already has) into the
    /// host and returns the script `WinId` that names it.
    pub fn adopt(&mut self, w: WinRef) -> WinId {
        self.windows.push(Some(w));
        self.windows.len() - 1
    }

    /// Registers a window procedure for `SetLegacyWinProc`; returns the
    /// opaque reference the script layer passes around.
    pub fn register_win_proc(&mut self, p: Rc<dyn WinProcInterface>) -> WinProcRef {
        let id = self.win_procs.len() + 1;
        self.win_procs.insert(id, p);
        id
    }

    fn get(&self, w: WinId) -> Option<WinRef> {
        self.window(w).cloned()
    }
}

impl WinHost for WinScriptHost {
    fn create_window(&mut self, clsid: u32) -> Option<WinId> {
        if let Some(w) = crate::com::create_window(clsid) {
            self.windows.push(Some(w));
            Some(self.windows.len() - 1)
        } else {
            self.missing_classes.push(clsid);
            None
        }
    }

    fn set_param(&mut self, w: WinId, id: u32, value: WinProp) {
        let Some(win) = self.get(w) else { return };
        let v = match value {
            WinProp::Variant(v) => v,
            WinProp::Bytes(b) => VariantValue::ArrayUint8(b),
            WinProp::Strings(s) => VariantValue::ArrayString(s),
        };
        win.set_param(id, Some(crate::rz::variant(v)));
    }

    fn set_flag(&mut self, w: WinId, mask: u32, on: bool) {
        if let Some(win) = self.get(w) {
            win.set_flag(mask, on);
        }
    }

    fn set_id(&mut self, w: WinId, id: u32) {
        if let Some(win) = self.get(w) {
            win.set_id(id);
        }
    }

    fn get_id(&self, w: WinId) -> u32 {
        self.window(w).map_or(0, |x| x.get_id())
    }

    fn set_area(&mut self, w: WinId, rect: [i32; 4]) {
        if let Some(win) = self.get(w) {
            win.set_area_rect(&framework::math::Rect::new(rect[0], rect[1], rect[2], rect[3]));
        }
    }

    fn set_position(&mut self, w: WinId, x: i32, y: i32) {
        if let Some(win) = self.get(w) {
            win.win_move_to(x, y);
        }
    }

    fn set_size(&mut self, w: WinId, width: i32, height: i32) {
        if let Some(win) = self.get(w) {
            win.set_size(width, height);
        }
    }

    fn set_fill_color(&mut self, w: WinId, r: u8, g: u8, b: u8) {
        if let Some(win) = self.get(w) {
            win.set_fill_color_rgb3(r, g, b);
        }
    }

    fn set_caption(&mut self, w: WinId, caption: &str) {
        if let Some(win) = self.get(w) {
            win.set_caption(caption);
        }
    }

    fn init(&mut self, w: WinId) {
        if let Some(win) = self.get(w) {
            win.init();
        }
    }

    fn add_child(&mut self, parent: Option<WinId>, child: WinId) {
        let Some(c) = self.get(child) else { return };
        let p = match parent {
            Some(p) => self.get(p),
            None => services::wm().and_then(|m| m.get_main_window()),
        };
        if let Some(p) = p {
            p.child_add(&c);
        }
    }

    fn pull_to_front(&mut self, w: WinId) {
        if let Some(win) = self.get(w) {
            win.pull_to_front();
        }
    }

    fn remove_window(&mut self, w: WinId) {
        let Some(win) = self.get(w) else { return };
        if let Some(p) = win.get_parent_win() {
            p.child_remove(&win);
        }
        win.shutdown();
    }

    fn is_win_gen(&self, w: WinId) -> bool {
        self.window(w).is_some_and(|x| x.query_interface(ids::IID_IGZWINGEN))
    }

    fn set_win_proc(&mut self, w: WinId, proc_: WinProcRef) {
        let (Some(win), Some(p)) = (self.get(w), self.win_procs.get(&proc_).cloned()) else { return };
        crate::controls::set_win_proc(&win, Some(p));
    }

    fn interpret_properties(&mut self, w: WinId, iid: u32, params: &[script::terp::Param], pre: bool) {
        if let Some(win) = self.get(w) {
            crate::script_props::interpret(iid, &win, params, pre);
        }
    }

    fn screen_size(&self) -> Option<(u32, u32)> {
        let main = services::wm()?.get_main_window()?;
        Some((main.get_w().cast_unsigned(), main.get_h().cast_unsigned()))
    }

    fn load_string(&mut self, group: u32, instance: u32) -> Option<String> {
        self.strings.as_ref().and_then(|f| f(group, instance))
    }

    fn native_resolution(&self, n: usize) -> Option<(i32, i32)> {
        self.native_resolutions.get(n).copied()
    }
}
