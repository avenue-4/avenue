//! Layout: the message target interface is at offset 0, the win proc interface at offset 8, and the refcount at offset 0x10 (the struct is 0x90 bytes). The window and child-window references at offsets 0x20..0x38 are `Option<WinRef>`, so their reference counting is handled by the `Rc`'s clone and drop.

use av_iface::msg::{self, MessageId, MessageServer2Ext as _};
use av_iface::prelude::ctx;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::{Rc, Weak};

use av_win::controls::btn::{WinBtnInterface, as_btn};
use av_win::controls::r#gen::as_win_gen;
use av_win::controls::slider::as_slider;
use av_win::controls::text::query_text;
use av_win::ids::IID_IGZWINSLIDER;
use av_win::ids::{IID_IGZWIN, IID_IGZWINBTN, IID_IGZWINTEXT};
use av_win::win::WinProcInterface;
use av_win::{Message, WinInterface, WinRef};
use framework::cast::*;
use framework::message2::{MessageRef, MessageServer2Interface, MessageTarget2Interface, TargetRef};

/// The `MessageTarget2Interface` interface, located at offset 0 of this struct.
pub const IID_IGZMESSAGETARGET2: u32 = 0x4522_94aa;
/// The `WinProcInterface` interface, located at offset 8 of this struct.
pub const IID_IGZWINPROC: u32 = 0x22e8_5d8e;
/// The `WinGenInterface` interface; its `set_win_proc` method is at vtable offset 0x38.
pub const IID_IGZWINGEN: u32 = 0x5386_d516;
/// Message that Init registers on `ID_WIN_28` and Shutdown removes from `ID_WIN_30`.
pub const MSG_GRAPHS_VIEW: u32 = <msg::GraphsView as MessageId>::ID;
/// IDs of the two child windows under the parent of the main window, stored at offsets 0x28 and 0x30.
pub const ID_WIN_28: u32 = 0x8a8b_5b72;
pub const ID_WIN_30: u32 = 0x8a8b_5b71;
/// Text window (inside `ID_WIN_30`) that receives the name of the time scale (`SetTimeScale`).
pub const ID_TIME_SCALE_TEXT: u32 = 0x8a28_71d9;
/// Children of `ID_WIN_28` and `ID_WIN_30` that receive the window `win` as the
/// notification target (Init).
pub const ID_NOTIFY_28: u32 = 0x0a8b_7e01;
pub const ID_NOTIFY_30: u32 = 0x0a8b_7e00;
pub const ID_NOTIFY_BOTH: u32 = 0xca8b_82f9;
/// Child (recursive) of `win` whose children receive `SetupGraphButtons` (Init).
pub const ID_GRAPH_BUTTONS: u32 = 0xaa92_44b6;
/// Group ID of the LTEXT strings used by `set_time_scale` and `refresh_graph`.
pub const STRING_GROUP: u32 = 0x6a23_1eaa;
/// Message ID used for the panel's buttons in the win proc message handler (parameter 1).
pub const MSG_GRAPH_BUTTON: u64 = 0x2872_59f6;
/// `DoWinProcMessage`: p1/p2 of the time-scale slider (0x887113a3 / 0xea4a7cf2).
pub const MSG_TIME_SCALE_SLIDER: u64 = 0x8871_13a3;
pub const ID_TIME_SCALE_SLIDER: u64 = 0xea4a_7cf2;
/// `ShowGraph`: the key of the graph's instance (`l352.f0 = 0xca4ad5456534284a`), instance = the graph.
pub const GRAPH_EXEMPLAR_TYPE: u32 = 0x6534_284a;
pub const GRAPH_EXEMPLAR_GROUP: u32 = 0xca4a_d545;
/// Properties of the graph exemplar read when showing the graph.
pub const PROP_GRAPH_TYPE: u32 = 0xaa4c_0d1b;
pub const PROP_GRAPH_TITLE: u32 = 0x8a41_6a99;
pub const PROP_ITEM_NAME: u32 = 0x20;
/// Window IDs of the three time-scale controls, looped over when showing the graph.
pub const TIME_SCALE_WINDOW_IDS: [u32; 3] = [0xea4a_7cf2, 0x8a28_71d9, 0x8a28_71d8];
/// Window ID of the child under the window at offset 0x30 that provides the graph area.
pub const GRAPH_AREA_WINDOW_ID: u32 = 0x8a4b_0aa0;
pub const IID_GRAPH_AREA_WINDOW: u32 = 0x22ba_0121;
/// Font from the font manager at offset 0x28, used for the graph title and axis labels.
pub const FONT_GRAPH_TITLE: u32 = 0xe9c8_6b5f;
pub const FONT_GRAPH_AXIS: u32 = 0xe9c8_6b6e;

/// Reads a `u32` value from the property holder's variant.
fn prop_u32(h: &dyn av_iface::PropertyHolderInterface, id: u32) -> Option<u32> {
    match h.get_property(id) {
        Some(p) => {
            let mut v: u32 = 0;
            if p.get_property_value().get_val_uint32(&mut v) & 0xff != 0 { Some(v) } else { None }
        }
        None => None,
    }
}
/// Reads a string property from the holder into `out`.
fn prop_string(h: &dyn av_iface::PropertyHolderInterface, id: u32, out: &mut framework::EngineString) {
    if let Some(p) = h.get_property(id) {
        p.get_property_value().get_val_string(out);
    }
}
/// SetFlag(0x800, false) in Init.
const FLAG_800: u32 = 0x800;

/// Time-scale table: six entries of 12 bytes each, holding the number of points, the days per point, and the string instance for the name.
pub const TIME_SCALE_TABLE: [(u32, u32, u32); 6] = [
    (12, 30, 0x2a5d_4165),
    (60, 30, 0xca5d_417f),
    (120, 30, 0xca5d_4184),
    (100, 182, 0x8a5d_4189),
    (100, 365, 0x8a5d_418e),
    (100, 1825, 0x2a5d_4194),
];

/// Maps a slider position to a valid `TIME_SCALE_TABLE` index, holding it at the nearest end.
fn slider_time_scale(value: i32) -> u32 {
    value.clamp(0, TIME_SCALE_TABLE.len().trunc::<i32>() - 1).cast_unsigned()
}

/// Per-line plot data, 72 bytes each, kept in a vector. The fields below are filled in by `refresh_graph`; `show_graph` also fills them in and may complete any that are missing.
#[derive(Clone, Debug, Default)]
pub struct LinePlotInfo {
    /// Type of the history, also the key of the map `plot_enabled`.
    pub type_a: u32,
    /// Second type, combined with the first by the operation in `op`.
    pub type_b: u32,
    /// The bar-graph series that receives this line's value.
    pub series: u32,
    /// 1 add, 2 subtract, 3 multiply, 4 divide (|b| > 1e-7); for the bars, 5 is the
    /// logarithmic scale of `axis_max` and the value after it.
    pub op: u32,
    /// Series color.
    pub rgb: [u8; 3],
    /// Value scale.
    pub scale: f32,
    /// Series name, a string; `ShowGraph` fills it with the string for `STRING_GROUP` and the
    /// series id.
    pub name: String,
    /// The series is on.
    pub enabled: bool,
}

/// Properties of the exemplar that give each series' type.
pub const PROP_SERIES_TYPE: u32 = 0x6a4a_ee40;
pub const PROP_SERIES_TYPE_B: u32 = 0x6a4a_ee5f;
pub const PROP_SERIES_OP: u32 = 0x6a4a_ee68;
pub const PROP_SERIES_NAME: u32 = 0x6a4a_eedc;
pub const PROP_SERIES_COLOR: u32 = 0x6a4a_eedf;
pub const PROP_SERIES_SCALE: u32 = 0x6a4a_eee2;
pub const PROP_SERIES_BAR: u32 = 0x6a4a_eee3;
pub const PROP_BAR_FILL_COLOR: u32 = 0x6a4a_eee4;
pub const PROP_BAR_OUTLINE_COLOR: u32 = 0x6a4a_eee5;
/// Float properties holding the axis min, max and tick values, stored at offsets 0x88, 0x84 and 0x8c.
pub const PROP_AXIS_MIN: u32 = 0xea4a_edc6;
pub const PROP_AXIS_MAX: u32 = 0x6a4a_eded;
pub const PROP_AXIS_TICK: u32 = 0x6a4a_edef;
/// Font for the legend, from the font manager at offset 0x28.
pub const FONT_GRAPH_LEGEND: u32 = 0xe9c8_6b5e;
/// Image used for the legend's buttons, and the sound id 0x4a5c31d7 assigned to slot 0.
pub const LEGEND_BTN_IMAGE: (u32, u32, u32) = (0x856d_dbac, 0x46a0_06b0, 0x1441_6245);
pub const LEGEND_BTN_SOUND: u32 = 0x4a5c_31d7;
/// The button ID for series i is this base plus i.
pub const LEGEND_BTN_ID_BASE: u32 = 0x0400_0000;

/// Calls `get_property` on the holder with this id.
fn series_prop(h: &dyn av_iface::PropertyHolderInterface, id: u32) -> Option<Rc<dyn av_iface::PropertyInterface>> {
    h.get_property(id)
}
/// The `ShowGraph` default for a list property: null, the default; otherwise, `i <` the count
/// of the value gives the u32 at index `i`, and beyond that the default.
fn series_u32(p: Option<&Rc<dyn av_iface::PropertyInterface>>, i: u32, def: u32) -> u32 {
    let Some(p) = p else { return def };
    let v = p.get_property_value();
    if i < v.get_count() { v.uint32_values().get(i as usize).copied().unwrap_or(def) } else { def }
}
/// Like [`series_u32`] but for f32 values.
fn series_f32(p: Option<&Rc<dyn av_iface::PropertyInterface>>, i: u32, def: f32) -> f32 {
    let Some(p) = p else { return def };
    let v = p.get_property_value();
    if i < v.get_count() { v.float32_values().get(i as usize).copied().unwrap_or(def) } else { def }
}
/// Three-byte color per series: if the count is greater than `3i`, gives the u8 values at
/// `3i..3i + 3`, otherwise the default.
fn series_rgb(p: Option<&Rc<dyn av_iface::PropertyInterface>>, i: u32, def: [u8; 3]) -> [u8; 3] {
    let Some(p) = p else { return def };
    let v = p.get_property_value();
    let k = i.wrapping_mul(3);
    if v.get_count() > k {
        let d = v.uint8_values();
        // A short array reads as 0.
        let at = |o: usize| d.get(k as usize + o).copied().unwrap_or_default();
        [at(0), at(1), at(2)]
    } else {
        def
    }
}
/// The series name: `cSLString(0x6a231eaa, id, true)` assigned to the `std::string`, or erase.
fn series_name(p: Option<&Rc<dyn av_iface::PropertyInterface>>, i: u32) -> Option<String> {
    let p = p?;
    let v = p.get_property_value();
    if i < v.get_count() {
        let id = v.uint32_values().get(i as usize).copied().unwrap_or_default();
        Some(::av_lib::sl_string::SLString::from_ids(STRING_GROUP, id, true).string.as_str().to_string())
    } else {
        None
    }
}

/// `SL::spMS2` as MessageServer2Interface.
fn sl_ms2() -> Option<Rc<dyn MessageServer2Interface>> {
    ctx().try_ms2()
}

/// Plain-data state of the graphs panel (everything except the window handles).
#[derive(Clone, Debug, Default)]
pub struct GraphsViewState {
    /// Reference count.
    pub ref_count: u32,
    /// Whether Init has already run.
    pub initialized: bool,
    /// Type of the graph shown (1 lines, 2 bars; `ShowGraph`).
    pub graph_type: u32,
    /// Selected option (ShowGraphType/SelectOption).
    pub selected_option: u32,
    pub is_visible: bool,
    /// Expanded.
    pub expanded: bool,
    /// A list of `LinePlotInfo`.
    pub plots: Vec<LinePlotInfo>,
    /// A map from type to whether the series is on.
    pub plot_enabled: BTreeMap<u32, bool>,
    pub series_count: u32,
    pub bar_series_count: u32,
    /// Index into `TIME_SCALE_TABLE`.
    pub time_scale_index: u32,
    /// The constructor does not write it, so it is zero here.
    pub axis_max: f32,
    pub axis_min: f32,
    pub axis_tick: f32,
}

const _: fn() = || {
    fn ok<T: Send + Sync>() {}
    ok::<GraphsViewState>();
};

/// GraphsViewWinProc.
pub struct GraphsViewWinProc {
    pub me: Weak<Self>,
    /// Plain-data state; never borrowed across a window, graph or message call.
    pub st: RefCell<GraphsViewState>,
    /// The win proc's window.
    pub win: RefCell<Option<WinRef>>,
    /// Child `ID_WIN_28` of the parent of `win` (the one visible when not expanded).
    pub collapsed_win: RefCell<Option<WinRef>>,
    /// Child `ID_WIN_30` of the parent of `win` (the one visible when expanded).
    pub expanded_win: RefCell<Option<WinRef>>,
    /// The current line graph or bar graph (`ShowGraph`).
    pub graph_win: RefCell<Option<WinRef>>,
}

impl GraphsViewWinProc {
    /// New instance: refcount 0, not initialized, option 1 selected, expanded, no plots; the window is stored when present.
    pub fn new(win: Option<WinRef>) -> Rc<Self> {
        Rc::new_cyclic(|me| Self {
            me: me.clone(),
            st: RefCell::new(GraphsViewState { selected_option: 1, expanded: true, ..Default::default() }),
            win: RefCell::new(win),
            collapsed_win: RefCell::new(None),
            expanded_win: RefCell::new(None),
            graph_win: RefCell::new(None),
        })
    }

    /// Only answers the message-target and win-proc interfaces (this struct itself and offset 8), adding a reference; other IIDs are rejected.
    pub fn query_interface(&self, iid: u32) -> bool {
        if iid == IID_IGZMESSAGETARGET2 || iid == IID_IGZWINPROC {
            self.add_ref();
            return true;
        }
        false
    }
    /// Increments the reference count.
    pub fn add_ref(&self) -> u32 {
        let n = self.st.borrow().ref_count.wrapping_add(1);
        self.st.borrow_mut().ref_count = n;
        n
    }
    /// Decrements the reference count while it is at least 2 and returns the new count. Below 2 it deletes the object and returns 0 without writing the counter; here the owner of the `Rc` frees it.
    pub fn release(&self) -> u32 {
        let n = self.st.borrow().ref_count;
        if n >= 2 {
            self.st.borrow_mut().ref_count = n - 1;
            return n - 1;
        }
        0
    }

    fn target(&self) -> Option<TargetRef> {
        self.me.upgrade().map(|r| r as TargetRef)
    }

    fn win_proc(&self) -> Option<Rc<dyn WinProcInterface>> {
        self.me.upgrade().map(|r| r as Rc<dyn WinProcInterface>)
    }

    /// Sets the win proc on `w` if it implements `WinGenInterface`.
    fn set_win_proc_on(w: &dyn WinInterface, p: Option<Rc<dyn WinProcInterface>>) {
        if let Some(g) = as_win_gen(w) {
            g.set_win_proc(p);
        }
    }

    /// Initialises the win proc. On the first call it finds the children with IDs `ID_WIN_28` and `ID_WIN_30` under the parent of the main window (offset 0x20) and stores them at 0x28 and 0x30, calls `set_time_scale(0)`, hides both, installs this proc on the main window and both children (`WinGenInterface` only), clears flag 0x800 on all three, adds a notification on `SL::spMS2`, and sets the flag at 0x14 to 1.
    /// On every call it sets the notification target to the main window on the recursive children of 0x28 and 0x30, and enumerates the children of `ID_GRAPH_BUTTONS` under the main window with the graph-button setup callback, if that window exists. Returns true. Missing windows are not checked for here and will panic.
    pub fn init(&self) -> bool {
        let win = self.win.borrow().clone().expect("this+0x20 null (the original does not test)");
        if !self.st.borrow().initialized {
            let parent = win.get_parent_win().expect("GetParentWin null (the original does not test)");
            let collapsed = parent.get_child_window_from_id(ID_WIN_28);
            *self.collapsed_win.borrow_mut() = collapsed;
            let expanded = parent.get_child_window_from_id(ID_WIN_30);
            *self.expanded_win.borrow_mut() = expanded;
            self.set_time_scale(0);
            let f28 = self.collapsed_win.borrow().clone().expect("this+0x28 null (the original does not test)");
            let f30 = self.expanded_win.borrow().clone().expect("this+0x30 null (the original does not test)");
            f28.hide_window();
            f30.hide_window();
            for w in [&win, &f28, &f30] {
                Self::set_win_proc_on(&**w, self.win_proc());
            }
            win.set_flag(FLAG_800, false);
            f28.set_flag(FLAG_800, false);
            f30.set_flag(FLAG_800, false);
            if let (Some(ms2), Some(t)) = (sl_ms2(), self.target()) {
                ms2.subscribe::<msg::GraphsView>(&t);
            }
            self.st.borrow_mut().initialized = true;
        }
        let f28 = self.collapsed_win.borrow().clone().expect("this+0x28 null (the original does not test)");
        let f30 = self.expanded_win.borrow().clone().expect("this+0x30 null (the original does not test)");
        let miss = "null recursive child (the original does not test)";
        f28.get_child_window_from_id_recursive(ID_NOTIFY_28).expect(miss).set_notification_target(Some(&win));
        f30.get_child_window_from_id_recursive(ID_NOTIFY_30).expect(miss).set_notification_target(Some(&win));
        f28.get_child_window_from_id_recursive(ID_NOTIFY_BOTH).expect(miss).set_notification_target(Some(&win));
        f30.get_child_window_from_id_recursive(ID_NOTIFY_BOTH).expect(miss).set_notification_target(Some(&win));
        if let Some(graph_buttons) = win.get_child_window_from_id_recursive(ID_GRAPH_BUTTONS) {
            let ctx = win.clone();
            graph_buttons.enum_children(IID_IGZWIN, &mut |p, id, c| setup_graph_buttons(p, id, c, Some(&ctx)));
        }
        true
    }

    /// Does nothing unless the flag at 0x14 is set. Otherwise it clears the flag, removes the notification from `SL::spMS2`, deletes the child at 0x30 from its parent if present, releases 0x38, clears the win proc on 0x20, 0x28 and 0x30 (`WinGenInterface` only), and releases 0x28 and 0x30. Returns true.
    /// When 0x38 is null the child delete is skipped rather than called with nothing, and null windows are skipped rather than queried.
    pub fn shutdown(&self) -> bool {
        if !self.st.borrow().initialized {
            return true;
        }
        self.st.borrow_mut().initialized = false;
        if let (Some(ms2), Some(t)) = (sl_ms2(), self.target()) {
            ms2.unsubscribe::<msg::GraphsView>(&t);
        }
        if let Some(f30) = self.expanded_win.borrow().clone()
            && let Some(g) = self.graph_win.borrow().clone()
        {
            f30.child_delete(&g);
        }
        let graph = self.graph_win.borrow_mut().take();
        drop(graph);
        for slot in [&self.win, &self.collapsed_win, &self.expanded_win] {
            let w = slot.borrow().clone();
            if let Some(w) = w {
                Self::set_win_proc_on(&*w, None);
            }
        }
        let collapsed = self.collapsed_win.borrow_mut().take();
        drop(collapsed);
        let expanded = self.expanded_win.borrow_mut().take();
        drop(expanded);
        true
    }

    /// Stores the scale, held within `TIME_SCALE_TABLE`, so every later lookup by the stored index is in range. If there is no window at 0x30, it stops there. Otherwise it finds the `ID_TIME_SCALE_TEXT` text window under 0x30 and sets its caption to the string from `STRING_GROUP` and the name in `TIME_SCALE_TABLE[scale].2`. If the graph (0x38) exists, it refreshes the graph and invalidates the window and its parents.
    /// Returns nothing.
    pub fn set_time_scale(&self, scale: u32) {
        let scale = scale.min(TIME_SCALE_TABLE.len().trunc::<u32>() - 1);
        self.st.borrow_mut().time_scale_index = scale;
        let Some(f30) = self.expanded_win.borrow().clone() else { return };
        if let Some(t) = f30.get_child_as_recursive(ID_TIME_SCALE_TEXT, IID_IGZWINTEXT)
            && let Some(text) = query_text(&*t)
        {
            let s = ::av_lib::sl_string::SLString::from_ids(STRING_GROUP, TIME_SCALE_TABLE[scale as usize].2, true);
            text.set_caption(s.string.as_str());
        }
        if self.graph_win.borrow().is_none() {
            return;
        }
        self.refresh_graph();
        let g = self.graph_win.borrow().clone();
        if let Some(g) = g {
            g.invalidate_self_and_parents();
        }
    }

    /// Hides one of the windows at 0x28/0x30 and shows the other: when expanded it shows 0x30 and hides 0x28. Stores the expanded flag at 0x41. Null windows are skipped.
    pub fn set_expanded(&self, expanded: bool) {
        let f28 = self.collapsed_win.borrow().clone();
        let f30 = self.expanded_win.borrow().clone();
        let (hide, show) = if expanded { (f28, f30) } else { (f30, f28) };
        if let Some(w) = hide {
            w.hide_window();
        }
        if let Some(w) = show {
            w.show_window();
        }
        self.st.borrow_mut().expanded = expanded;
    }

    /// Does nothing without the main window at 0x20. Otherwise the buttons found recursively under the main window with IDs `0x1c + 0x4000` and `0x1c + 0x4100` are unchecked, then the buttons with IDs `option + 0x4000` and `option + 0x4100` are checked. Does not change 0x1c.
    pub fn select_option(&self, option: u32) {
        let Some(win) = self.win.borrow().clone() else { return };
        let cur = self.st.borrow().selected_option;
        for (id, on) in [
            (cur.wrapping_add(0x4000), false),
            (cur.wrapping_add(0x4100), false),
            (option.wrapping_add(0x4000), true),
            (option.wrapping_add(0x4100), true),
        ] {
            if let Some(c) = win.get_child_as_recursive(id, IID_IGZWINBTN)
                && let Some(b) = as_btn(&*c)
            {
                b.set_btn_flag(1, on);
            }
        }
    }

    /// Rebuilds the graph from the current data. Does nothing without a graph (0x38).
    /// For line graphs (type 1), clears all series and sets the series count. Each series whose button (ID `0x4000000 + i`) is off is left out; its state is stored at 0x40 and in the map at 0x60. The others get their series info, with the colour taken from the graphics system at offset 0x118.
    /// Dates start from today minus 4, rounded up to the scale's step (0x80), then moved back by n + 1 steps, giving n + 1 points. Before the city's start a point is 0; otherwise it is the point value at date + step, combined with the second type and multiplied by the scale, and inserted as data. Labels are set at 0 and n, then the axes are refreshed with `Self::refresh_axis`.
    /// For bar graphs (type 2), each series gets one point for today, set as its data. Operation 5 is used on a log scale.
    pub fn refresh_graph(&self) {
        let Some(gw) = self.graph_win.borrow().clone() else { return };
        let graph_type = self.st.borrow().graph_type;
        match graph_type {
            1 => self.refresh_line_graph(&gw),
            2 => self.refresh_bar_graph(&gw),
            _ => {}
        }
    }

    /// Line-graph half of `refresh_graph`.
    fn refresh_line_graph(&self, gw: &WinRef) {
        use av_win::controls::graph::line::{LineGraphSeriesInfo, query_line_graph};
        use framework::date::{DateInterface, SharedDate};
        let Some(lg) = query_line_graph(&**gw) else { return };
        let scale = self.st.borrow().time_scale_index as usize;
        lg.remove_all_series();
        let series_count = self.st.borrow().series_count;
        lg.set_series_count(series_count);
        if self.st.borrow().series_count != 0 {
            let mut added = 0u32;
            let mut i = 0u32;
            loop {
                let btn = gw.get_child_as(0x0400_0000u32.wrapping_add(i), IID_IGZWINBTN);
                let show = if let Some(b) = btn {
                    let on = as_btn(&*b).expect("cIGZWinBtn").get_btn_flag(1);
                    {
                        let mut st = self.st.borrow_mut();
                        st.plots[i as usize].enabled = on;
                        let ty = st.plots[i as usize].type_a;
                        st.plot_enabled.insert(ty, on);
                    }
                    on
                } else {
                    self.st.borrow_mut().plots[i as usize].enabled = true;
                    true
                };
                if show {
                    let rgb = self.st.borrow().plots[i as usize].rgb;
                    let color =
                        av_win::services::gs().expect("RZ::GS()").convert_rgb_value_to_native(rgb[0], rgb[1], rgb[2]);
                    let info = LineGraphSeriesInfo {
                        use_symbol: false,
                        symbol_char: 0x41,
                        symbol_size: 12,
                        draw_line: true,
                        color,
                        line_thickness: 1,
                        name: String::new(),
                    };
                    lg.set_series_info(&info, added);
                    added += 1;
                }
                // `ebx = 0x4000000 + i`, `cmp series_count, ebx + 0xfc000001; ja`.
                if self.st.borrow().series_count <= i.wrapping_add(1) {
                    break;
                }
                i += 1;
            }
        }
        let sim = ctx().simulator();
        let cur = SharedDate::new((sim.get_sim_date_number().cast_unsigned()).wrapping_sub(4));
        let start = SharedDate::default();
        sim.get_sim_start_date(&start);
        let city = ctx().city();
        let hw = city.get_history_warehouse().expect("GetHistoryWarehouse (the original does not test)");
        let (count, step, _) = TIME_SCALE_TABLE[scale];
        let d = cur.day_number();
        let up = step.wrapping_add(d).wrapping_sub(1);
        cur.set_4(up.wrapping_sub(up % step));
        let d = cur.day_number();
        cur.set_4(d.wrapping_sub(count.wrapping_add(1).wrapping_mul(step)));
        let mut cur = cur;
        let mut k = 0u32;
        loop {
            let next = SharedDate::new(cur.day_number().wrapping_add(step));
            let _prev = SharedDate::new(cur.day_number().wrapping_sub(1));
            let mut series = 0u32;
            let n = self.st.borrow().series_count;
            let mut j = 0usize;
            while (j.trunc::<u32>()) < n {
                let p = self.st.borrow().plots[j].clone();
                if p.enabled {
                    let mut a = 0f32;
                    let mut b = 0f32;
                    let v = if cur.le(&start) {
                        Self::combine(p.op, a, b)
                    } else {
                        if !hw.get_point(p.type_a, &next, &mut a) {
                            a = 0.0;
                        }
                        if p.op == 0 {
                            a
                        } else {
                            if !hw.get_point(p.type_b, &next, &mut b) {
                                b = 0.0;
                            }
                            Self::combine(p.op, a, b)
                        }
                    };
                    lg.insert_data(v * p.scale, series, 0xffff_ffff);
                    series += 1;
                }
                j += 1;
            }
            cur = SharedDate::new(next.day_number());
            let more = k < count;
            k = k.wrapping_add(1);
            if !more {
                break;
            }
        }
        lg.remove_category_names();
        let time_scale_index = self.st.borrow().time_scale_index;
        let first = ::av_lib::sl_string::SLString::from_ids(
            STRING_GROUP,
            TIME_SCALE_TABLE[time_scale_index as usize].2.wrapping_add(1),
            true,
        );
        lg.insert_category_name(first.string.as_str(), 0);
        let last = ::av_lib::sl_string::SLString::from_ids(STRING_GROUP, 0x8a5d_420d, true);
        lg.insert_category_name(last.string.as_str(), count);
        let hi = lg.get_highest_axis_value(1);
        let lo0 = lg.get_lowest_axis_value(1);
        let lo = if 0.0 < lo0 { 0.0 } else { lo0 };
        let g = av_win::controls::graph::query_graph(&**gw).expect("cIGZGraph of +0x38");
        self.refresh_axis(&*g, hi, lo, true);
    }

    /// Applies the operation to `a` and `b`, computed in double precision: 1 adds, 2 subtracts, 3 multiplies, 4 divides (only when |b| > 1e-7, otherwise returns 0). Any other operation returns `a` unchanged.
    fn combine(op: u32, a: f32, b: f32) -> f32 {
        match op {
            1 => b + a,
            2 => a - b,
            3 => b * a,
            4 => {
                if f64::from(b.abs()) > 1e-7 {
                    a / b
                } else {
                    0.0
                }
            }
            _ => a,
        }
    }

    /// Sets the axis range. The top is `hi` (or the largest value if the stored top at 0x84 is set), and the bottom is `lo` (or the value at 0x88). The difference chooses the decimal places (0x580) and the tick step: 0 gives step 0.2 and top 1; up to 2 gives step 0.5 and a rounded-up top; otherwise the step is the order of magnitude (dividing by 10 while the value is 100 or more) times 10, 5, 4, 2 or 1. Without a stored top, the top is `top / 0.95` in double precision.
    /// For line graphs, also sets axis 0's minimum to 0, axis 1's minimum to the bottom and maximum to the top, and axis 1's major tick spacing to the value at 0x8c or the step.
    fn refresh_axis(&self, g: &dyn av_win::controls::graph::GraphInterface, hi: f32, lo: f32, line: bool) {
        const NEG_MAX: f32 = f32::from_bits(0xff7f_ffff); // Most negative finite `f32`.
        const POS_MAX: f32 = f32::from_bits(0x7f7f_ffff); // Largest finite `f32`.
        let f84 = self.st.borrow().axis_max;
        let f88 = self.st.borrow().axis_min;
        // cmpneqss: NaN counts as different.
        let top0 = if f84 == NEG_MAX { hi } else { f84 };
        let bot = if f88 == POS_MAX { lo } else { f88 };
        let d = top0 - bot;
        let n = if d.is_nan() || d >= 9.223_372e18 || d < -9.223_372e18 {
            0
        } else {
            (d.trunc_sat::<i64>()).trunc::<i32>()
        };
        let (top, tick);
        if n == 0 {
            g.set_major_tick_decimal_places(1, 1);
            tick = f32::from_bits(0x3e4c_cccd); // Tick step used when the axis range is zero.
            top = 1.0;
        } else if (n.cast_unsigned()) <= 2 {
            g.set_major_tick_decimal_places(1, 1);
            top = top0.ceil();
            tick = 0.5;
        } else {
            let mut n = n.cast_unsigned();
            let mut mult = 1u32;
            if n >= 100 {
                loop {
                    mult = mult.wrapping_mul(10);
                    let e = n.wrapping_add(9);
                    n = e / 10;
                    if e <= 999 {
                        break;
                    }
                }
            }
            tick = if n >= 51 {
                (f64::from(mult) * 10.0).to_f32_lossy()
            } else if n >= 21 {
                (f64::from(mult) * 5.0).to_f32_lossy()
            } else if n >= 11 {
                (f64::from(mult) * 4.0).to_f32_lossy()
            } else if n >= 6 {
                (f64::from(mult) + f64::from(mult)).to_f32_lossy()
            } else {
                mult.to_f32_lossy()
            };
            top = if f84 == NEG_MAX { (f64::from(top0) / 0.95).to_f32_lossy() } else { top0 };
            g.set_major_tick_decimal_places(1, 0);
        }
        let f8c = self.st.borrow().axis_tick;
        if line {
            g.set_axis_min_value(0, 0.0);
        }
        g.set_axis_min_value(1, bot);
        g.set_axis_max_value(1, top);
        g.set_major_tick_spacing(1, if f8c == 0.0 { tick } else { f8c });
    }

    /// Bar-graph half of `refresh_graph`.
    fn refresh_bar_graph(&self, gw: &WinRef) {
        use av_win::controls::graph::bar::query_bar_graph;
        use framework::date::{DateInterface, SharedDate};
        const NEG_MAX: f32 = f32::from_bits(0xff7f_ffff);
        const POS_MAX: f32 = f32::from_bits(0x7f7f_ffff);
        let Some(bg) = query_bar_graph(&**gw) else { return };
        let sim = ctx().simulator();
        let today = SharedDate::new(sim.get_sim_date_number().cast_unsigned());
        let _back = SharedDate::new(today.day_number().wrapping_sub(60));
        let city = ctx().city();
        let hw = city.get_history_warehouse().expect("GetHistoryWarehouse (the original does not test)");
        // 16 vector<float> on the stack (0x180 B); bar_series_count > 16 would run past the end in the original.
        let mut data: Vec<Vec<f32>> = vec![Vec::new(); 16];
        let mut s = 0u32;
        while s < self.st.borrow().bar_series_count {
            data[s as usize].resize(self.st.borrow().series_count as usize, 0.0);
            s += 1;
        }
        let mut i = 0u32;
        while i < self.st.borrow().series_count {
            let p = self.st.borrow().plots[i as usize].clone();
            let mut v = 0f32;
            if !hw.get_point(p.type_a, &today, &mut v) {
                v = 0.0;
            }
            if p.op == 5 {
                let f84 = self.st.borrow().axis_max;
                let f88 = self.st.borrow().axis_min;
                if !(f84 == NEG_MAX) && !(f88 == POS_MAX) {
                    let parts = if v > 0.0 {
                        Some((v / f84, framework::x86_libm::logf(v), f84, framework::x86_libm::logf(f84)))
                    } else if 0.0 > v {
                        Some((v / f88, framework::x86_libm::logf(-v), f88, framework::x86_libm::logf(-f88)))
                    } else {
                        None
                    };
                    if let Some((t, l, k, dl)) = parts {
                        let sum = l / dl + t;
                        v = (f64::from(sum) * (f64::from(k) * 0.5)).to_f32_lossy();
                    }
                }
            }
            data[p.series as usize][i as usize] = v * p.scale;
            i += 1;
        }
        let mut s = 0u32;
        while s < self.st.borrow().bar_series_count {
            bg.set_data_vec(&data[s as usize], s);
            s += 1;
        }
        let hi = bg.get_highest_axis_value(1);
        self.refresh_axis(bg.as_graph_dyn(), hi, 0.0, false);
    }

    /// Initialises the axis properties in both branches of `show_graph`: the value at 0x84 is set to `-f32::MAX`, 0x88 to `f32::MAX`, and 0x8c to 0. Then the float properties 0xea4aedc6 (into 0x88), 0x6a4aeded (into 0x84) and 0x6a4aedef (into 0x8c) are read from the holder.
    fn load_axis_properties(&self, h: &Rc<dyn av_iface::PropertyHolderInterface>) {
        self.st.borrow_mut().axis_max = f32::from_bits(0xff7f_ffff);
        self.st.borrow_mut().axis_min = f32::from_bits(0x7f7f_ffff);
        self.st.borrow_mut().axis_tick = 0.0;
        let mut v = self.st.borrow().axis_min;
        ::av_lib::property::PropertyHelp::get_property_value_float32(&**h, PROP_AXIS_MIN, &mut v);
        self.st.borrow_mut().axis_min = v;
        let mut v = self.st.borrow().axis_max;
        ::av_lib::property::PropertyHelp::get_property_value_float32(&**h, PROP_AXIS_MAX, &mut v);
        self.st.borrow_mut().axis_max = v;
        let mut v = self.st.borrow().axis_tick;
        ::av_lib::property::PropertyHelp::get_property_value_float32(&**h, PROP_AXIS_TICK, &mut v);
        self.st.borrow_mut().axis_tick = v;
    }

    /// Bars branch of `ShowGraph`: sets the graph area to (45, 20, W - 2, H - 20) of the area, then queries the bar-graph interface. If that succeeds, it sets the series count to 1 and sizes the type list to the type count.
    /// For each series it reads the type, the name (also inserted as a category name when read), the scale (default 1), the bar index (the bar count becomes max(count, bar + 1)) and the operation.
    /// The bar count is limited to 16, and only when there are series. The series count is then set to it.
    /// For each bar it sets the fill colors (default 170/187/195) and the outline (default 103/113/118).
    /// Then it loads the axis properties, refreshes the graph and releases the query reference.
    fn show_bar_graph(
        &self,
        g: &WinRef,
        gr: &dyn av_win::controls::graph::GraphInterface,
        area: &framework::math::Rect,
        h: &Rc<dyn av_iface::PropertyHolderInterface>,
    ) {
        use av_win::controls::graph::bar::query_bar_graph;
        gr.set_graph_area(&framework::math::Rect::new(45, 20, area.right - 2 - area.left, area.bottom - 20 - area.top));
        let Some(bg) = query_bar_graph(&**g) else { return };
        bg.set_series_count(1);
        let types = series_prop(&**h, PROP_SERIES_TYPE);
        let names = series_prop(&**h, PROP_SERIES_NAME);
        let scales = series_prop(&**h, PROP_SERIES_SCALE);
        let bars = series_prop(&**h, PROP_SERIES_BAR);
        let fills = series_prop(&**h, PROP_BAR_FILL_COLOR);
        let outlines = series_prop(&**h, PROP_BAR_OUTLINE_COLOR);
        let ops = series_prop(&**h, PROP_SERIES_OP);
        let n = match &types {
            Some(p) => p.get_property_value().get_count(),
            None => 0,
        };
        self.st.borrow_mut().series_count = n;
        self.st.borrow_mut().plots.resize(n as usize, LinePlotInfo::default());
        self.st.borrow_mut().bar_series_count = 1;
        if self.st.borrow().series_count != 0 {
            let mut i = 0u32;
            loop {
                let ty = series_u32(types.as_ref(), i, 0);
                self.st.borrow_mut().plots[i as usize].type_a = ty;
                match series_name(names.as_ref(), i) {
                    Some(name) => {
                        self.st.borrow_mut().plots[i as usize].name = name.clone();
                        bg.insert_category_name(&name, i);
                    }
                    None => self.st.borrow_mut().plots[i as usize].name.clear(),
                }
                self.st.borrow_mut().plots[i as usize].scale = series_f32(scales.as_ref(), i, 1.0);
                let bar = match &bars {
                    Some(p) if i < p.get_property_value().get_count() => {
                        let b = series_u32(bars.as_ref(), i, 0);
                        let c = self.st.borrow().bar_series_count;
                        self.st.borrow_mut().bar_series_count =
                            if c >= b.wrapping_add(1) { c } else { b.wrapping_add(1) };
                        b
                    }
                    _ => 0,
                };
                self.st.borrow_mut().plots[i as usize].series = bar;
                self.st.borrow_mut().plots[i as usize].op = series_u32(ops.as_ref(), i, 0);
                i += 1;
                if self.st.borrow().series_count <= i {
                    break;
                }
            }
            if self.st.borrow().bar_series_count >= 16 {
                self.st.borrow_mut().bar_series_count = 16;
            }
        }
        let bar_series_count = self.st.borrow().bar_series_count;
        bg.set_series_count(bar_series_count);
        let gs = av_win::services::gs().expect("RZ::GS()");
        let mut s = 0u32;
        while s < self.st.borrow().bar_series_count {
            let [r, g2, b] = series_rgb(fills.as_ref(), s, [170, 187, 195]);
            bg.set_bar_fill_color(gs.convert_rgb_value_to_native(r, g2, b), s);
            let [r, g2, b] = series_rgb(outlines.as_ref(), s, [103, 113, 118]);
            bg.set_bar_outline_color(gs.convert_rgb_value_to_native(r, g2, b), s);
            s += 1;
        }
        self.load_axis_properties(h);
        self.refresh_graph();
    }

    /// Lines branch of `ShowGraph`: sets the graph area to (45, 20, W - 110, H - 20) and takes the legend font from `WCM` (resource ID `0xe9c86b5e`).
    /// It queries the line-graph interface and, if that succeeds, sets major tick usage (0, 1) and minor tick usage (0, 0). It sizes the type list to the type count.
    /// For each series, starting at y = 20, it reads the two types, the operation, the name, the color (default 0/0/0), the scale (default 1) and the entry's flag from the map (absent means on).
    /// With 3 or more series, it adds a button as a child of the graph at (W - 108, y, W - 92, y + 16) with ID `0x4000000 + i`, targeting the graph's target, and sets its flag, sound and style. The legend then starts at W - 90; otherwise it starts at W - 106.
    /// The legend adds a color square at (x, y + 3, x + 10, y + 9), outlined in `line_color`, and the name at (x + 14, y, W - 4, y + 10). The name's text area is measured with `CalculateTextArea`, the font is set with flag 0x80000000, and the color is 63/73/103. Then y += height + 4.
    /// Then it loads the axis properties, refreshes the graph and releases the query reference. The new button is not released, because the child add keeps the reference.
    fn show_line_graph(
        &self,
        g: &WinRef,
        gr: &dyn av_win::controls::graph::GraphInterface,
        area: &framework::math::Rect,
        h: &Rc<dyn av_iface::PropertyHolderInterface>,
        line_color: u32,
    ) {
        use av_win::controls::graph::line::query_line_graph;
        gr.set_graph_area(&framework::math::Rect::new(
            45,
            20,
            area.right - 110 - area.left,
            area.bottom - 20 - area.top,
        ));
        let font = av_win::services::wcm().expect("RZ::WCM()").system_font(FONT_GRAPH_LEGEND.cast_signed());
        let Some(_lg) = query_line_graph(&**g) else { return };
        gr.set_major_tick_usage(0, 1);
        gr.set_minor_tick_usage(0, 0);
        let types = series_prop(&**h, PROP_SERIES_TYPE);
        let types_b = series_prop(&**h, PROP_SERIES_TYPE_B);
        let ops = series_prop(&**h, PROP_SERIES_OP);
        let names = series_prop(&**h, PROP_SERIES_NAME);
        let colors = series_prop(&**h, PROP_SERIES_COLOR);
        let scales = series_prop(&**h, PROP_SERIES_SCALE);
        let n = match &types {
            Some(p) => p.get_property_value().get_count(),
            None => 0,
        };
        self.st.borrow_mut().series_count = n;
        self.st.borrow_mut().plots.resize(n as usize, LinePlotInfo::default());
        if self.st.borrow().series_count != 0 {
            let gs = av_win::services::gs().expect("RZ::GS()");
            let width = area.right - area.left;
            let mut y: i32 = 20;
            let mut i = 0u32;
            loop {
                let ty = series_u32(types.as_ref(), i, 0);
                let enabled = {
                    let mut st = self.st.borrow_mut();
                    let st = &mut *st;
                    let p = &mut st.plots[i as usize];
                    p.type_a = ty;
                    p.type_b = series_u32(types_b.as_ref(), i, 0);
                    p.op = series_u32(ops.as_ref(), i, 0);
                    match series_name(names.as_ref(), i) {
                        Some(name) => p.name = name,
                        None => p.name.clear(),
                    }
                    p.rgb = series_rgb(colors.as_ref(), i, [0, 0, 0]);
                    p.scale = series_f32(scales.as_ref(), i, 1.0);
                    // std::map<unsigned, bool>::find (lower_bound + `!(ty < key)`).
                    p.enabled = match st.plot_enabled.get(&ty) {
                        Some(&on) => on,
                        None => true,
                    };
                    p.enabled
                };
                let x = if self.st.borrow().series_count >= 3 {
                    let (t, gid, inst) = LEGEND_BTN_IMAGE;
                    let img = ::av_lib::sl_buffer::SLBuffer::from_ids(t, gid, inst, 1, false);
                    let btn = av_win::controls::btn::WinBtn::new();
                    let bw: WinRef = btn.clone();
                    bw.set_area(width - 108, y, width - 92, y + 16);
                    bw.set_id(LEGEND_BTN_ID_BASE.wrapping_add(i));
                    bw.set_notification_target(self.win.borrow().as_ref());
                    btn.set_btn_flag(1, enabled);
                    btn.set_sound_id(0, LEGEND_BTN_SOUND);
                    let image = img
                        .buffer
                        .clone()
                        .map(|b| Rc::new(av_win::graphic_bind::GBuf(b)) as Rc<dyn av_win::draw::BufferInterface>);
                    btn.set_style(4, image, None);
                    g.child_add(&bw);
                    drop(img);
                    width - 90
                } else {
                    width - 106
                };
                let text = gr.add_misc_graph_text_info();
                let rect = gr.add_misc_graph_rect();
                rect.rect.set(framework::math::Rect::new(x, y + 3, x + 10, y + 9));
                rect.outline.set(true);
                rect.fill.set(true);
                rect.thickness.set(1);
                rect.outline_color.set(line_color);
                let rgb = self.st.borrow().plots[i as usize].rgb;
                rect.fill_color.set(gs.convert_rgb_value_to_native(rgb[0], rgb[1], rgb[2]));
                *text.text.borrow_mut() = self.st.borrow().plots[i as usize].name.clone();
                let mut r = framework::math::Rect::new(rect.rect.get().right + 4, y, width - 4, y + 10);
                {
                    let f = font.as_ref().expect("font 0xe9c86b5e null (the original does not test)");
                    let s = text.text.borrow().clone();
                    f.calculate_text_area(s.as_bytes(), &mut r, true, true);
                }
                text.rect.set(r);
                text.align.set(0);
                text.outline.set(false);
                text.fill.set(false);
                text.set_font(font.clone(), 0x8000_0000);
                text.font_color.set(gs.convert_rgb_value_to_native(63, 73, 103));
                let r = text.rect.get();
                y = r.bottom.wrapping_add(y).wrapping_add(4).wrapping_sub(r.top);
                i += 1;
                if self.st.borrow().series_count <= i {
                    break;
                }
            }
        }
        self.load_axis_properties(h);
        self.refresh_graph();
    }

    /// `ShowGraph(graph)`: without a graph holder nothing happens. If a previous graph child exists, it is deleted from the holder and released.
    /// It then fetches the exemplar for (`GRAPH_EXEMPLAR_TYPE`, `GRAPH_EXEMPLAR_GROUP`, graph) from the resource manager. Without an exemplar, nothing else happens.
    /// With an exemplar, it reads the type property (0xaa4c0d1b) and the title string (0x8a416a99), falling back to property 0x20 if the string is missing.
    /// For a new type, it empties the type list and releases the old graph child. Types 1, 2 and 3 create a line, bar or pie graph respectively.
    /// Time-scale windows (`TIME_SCALE_WINDOW_IDS`) appear only on line graphs. The area of the child `GRAPH_AREA_WINDOW_ID` is read and set, the child is added, and fonts and colors are applied. The title is set, the line or bar details are filled in, and the graph is shown. For other types only the stored type is set.
    /// The resource manager's null case is not checked: here a null resource manager is treated as a missing exemplar.
    /// Without the child `GRAPH_AREA_WINDOW_ID`, the area is set to the zero rectangle.
    pub fn show_graph(&self, graph: u32) {
        let Some(f30) = self.expanded_win.borrow().clone() else { return };
        let old = self.graph_win.borrow().clone();
        if let Some(g) = old {
            f30.child_delete(&g);
            let prev_graph = self.graph_win.borrow_mut().take();
            drop(prev_graph);
        }
        let key = av_iface::PersistResourceKey {
            type_id: GRAPH_EXEMPLAR_TYPE,
            group_id: GRAPH_EXEMPLAR_GROUP,
            instance_id: graph,
        };
        let Some(rm) = ctx().try_rm() else { return };
        let Some(ex) = av_iface::sl::rm_get::<dyn av_iface::ResExemplarInterface>(&*rm, &key) else { return };
        // The exemplar's property holder.
        let holder = ex.as_isc_property_holder();
        let mut ty: u32 = 0;
        if let Some(h) = holder.as_deref()
            && let Some(v) = prop_u32(h, PROP_GRAPH_TYPE)
        {
            ty = v;
        }
        let mut title = framework::EngineString::new();
        if !::av_lib::sl_string::load_exemplar_string_from_holder(&mut title, holder.as_ref(), PROP_GRAPH_TITLE, None)
            && let Some(h) = holder.as_deref()
        {
            prop_string(h, PROP_ITEM_NAME, &mut title);
        }
        if self.st.borrow().graph_type != ty {
            self.st.borrow_mut().plots.clear();
            let old = self.graph_win.borrow().clone();
            if let Some(g) = old {
                f30.child_delete(&g);
                let old_graph = self.graph_win.borrow_mut().take();
                drop(old_graph);
            }
        }
        self.st.borrow_mut().graph_type = ty;
        let g: WinRef = match ty {
            1 => crate::graphs_view_win_proc::AntialiasedLineGraph::new(),
            2 => av_win::controls::graph::bar::WinBarGraph::new(),
            3 => av_win::controls::graph::pie::WinPieGraph::new(),
            _ => return,
        };
        let old = self.graph_win.replace(Some(g.clone()));
        drop(old);
        for id in TIME_SCALE_WINDOW_IDS {
            if let Some(w) = f30.get_child_window_from_id_recursive(id) {
                if self.st.borrow().graph_type == 1 {
                    w.show_window();
                } else {
                    w.hide_window();
                }
                w.invalidate_self_and_parents();
            }
        }
        let mut area = framework::math::Rect::default();
        if let Some(a) = f30.get_child_as(GRAPH_AREA_WINDOW_ID, IID_GRAPH_AREA_WINDOW) {
            area = a.get_area();
        }
        g.set_area_rect(&area);
        f30.child_add(&g);
        let gs = av_win::services::gs().expect("RZ::GS()");
        let wcm = av_win::services::wcm().expect("RZ::WCM()");
        let text_color = gs.convert_rgb_value_to_native(63, 73, 103);
        let title_font = wcm.system_font(FONT_GRAPH_TITLE.cast_signed());
        let axis_font = wcm.system_font(FONT_GRAPH_AXIS.cast_signed());
        let gr = av_win::controls::graph::query_graph(&*g).expect("cIGZGraph");
        gr.set_title_font(title_font, text_color);
        gr.set_axis_label_font(0, axis_font.clone(), text_color);
        gr.set_axis_label_font(1, axis_font.clone(), text_color);
        gr.set_axis_tick_font(0, axis_font.clone(), text_color);
        gr.set_axis_tick_font(1, axis_font, text_color);
        let line_color = gs.convert_rgb_value_to_native(170, 187, 195);
        gr.set_background_outline(false);
        gr.set_background_fill_color(gs.convert_rgb_value_to_native(218, 224, 229));
        gr.set_graph_area_outline_and_fill(true, true);
        gr.set_graph_area_outline_color(gs.convert_rgb_value_to_native(174, 191, 192));
        gr.set_graph_area_fill_color(gs.convert_rgb_value_to_native(239, 243, 247));
        gr.set_axis_line_color(line_color);
        gr.set_tick_color(line_color);
        gr.set_axis_tick_text_drawing(0, 1);
        gr.set_title(title.as_str(), false);
        let graph_type = self.st.borrow().graph_type;
        match graph_type {
            1 => {
                let h = holder.as_ref().expect("AsISCPropertyHolder null (the original does not test)");
                self.show_line_graph(&g, &*gr, &area, h, line_color);
            }
            2 => {
                let h = holder.as_ref().expect("AsISCPropertyHolder null (the original does not test)");
                self.show_bar_graph(&g, &*gr, &area, h);
            }
            _ => {}
        }
        g.show_window();
    }
    /// `ShowWindow()`: calls `ShowGraph` with the current graph, then `SelectOption`, and sets the visible flag to true.
    /// It shows the area window, then the expanded window or, if not expanded, the collapsed one. Null windows are skipped.
    pub fn show_window(&self) {
        let selected = self.st.borrow().selected_option;
        self.show_graph(selected);
        self.select_option(selected);
        self.st.borrow_mut().is_visible = true;
        if let Some(w) = self.win.borrow().clone() {
            w.show_window();
        }
        let child = if self.st.borrow().expanded {
            self.expanded_win.borrow().clone()
        } else {
            self.collapsed_win.borrow().clone()
        };
        if let Some(child) = child {
            child.show_window();
        }
    }
    /// `HideWindow()`: if the area window exists, it calls `ShowGraph(0)`, hides the area window and clears the visible flag.
    /// Then it hides the expanded and collapsed windows, if they exist.
    pub fn hide_window(&self) {
        let win = self.win.borrow().clone();
        if let Some(w) = win {
            self.show_graph(0);
            w.hide_window();
            self.st.borrow_mut().is_visible = false;
        }
        if let Some(w) = self.expanded_win.borrow().clone() {
            w.hide_window();
        }
        if let Some(w) = self.collapsed_win.borrow().clone() {
            w.hide_window();
        }
    }
    /// `ShowGraphType(graph)`: if the graph type changes, it runs `SelectOption`, `ShowGraph` and updates the stored graph.
    /// Then it shows the window, hides the collapsed window, shows the expanded window and sets the second flag to 1. Returns nothing. Null windows are skipped.
    pub fn show_graph_type(&self, graph: u32) {
        if self.st.borrow().selected_option != graph {
            self.select_option(graph);
            self.show_graph(graph);
            self.st.borrow_mut().selected_option = graph;
        }
        self.show_window();
        if let Some(w) = self.collapsed_win.borrow().clone() {
            w.hide_window();
        }
        if let Some(w) = self.expanded_win.borrow().clone() {
            w.show_window();
        }
        self.st.borrow_mut().expanded = true;
    }
    /// Returns the visible flag.
    pub fn is_visible(&self) -> bool {
        self.st.borrow().is_visible
    }
}

/// Callback for the child enumeration during init: sets each child's notification target to the context, then returns true.
pub fn setup_graph_buttons(_parent: &dyn WinInterface, _id: u32, child: &WinRef, ctx: Option<&WinRef>) -> bool {
    child.set_notification_target(ctx);
    true
}

/// Drop: shuts down the view, then releases the area window, the map, the vector and the expanded, collapsed and graph windows, in that order. The windows may already be null after a shutdown that sets the flag.
impl Drop for GraphsViewWinProc {
    fn drop(&mut self) {
        self.shutdown();
        drop(self.win.get_mut().take());
        let st = self.st.get_mut();
        std::mem::take(&mut st.plot_enabled);
        std::mem::take(&mut st.plots);
        drop(self.graph_win.get_mut().take());
        drop(self.expanded_win.get_mut().take());
        drop(self.collapsed_win.get_mut().take());
    }
}

impl WinProcInterface for GraphsViewWinProc {
    /// Forwards the interface query to the embedded subobject.
    fn query_interface(&self, iid: u32) -> bool {
        GraphsViewWinProc::query_interface(self, iid)
    }
    /// Handles a message only while the area window is visible, and only for command messages that the tutorial's UI filter lets through. A blocked message returns true.
    /// `MSG_TIME_SCALE_SLIDER` with `ID_TIME_SCALE_SLIDER`: reads the slider from the message's window, takes its value as the scale, and calls `SetTimeScale` if it changed.
    /// `MSG_GRAPH_BUTTON`: `ID_NOTIFY_30` collapses, `ID_NOTIFY_28` expands and `ID_NOTIFY_BOTH` toggles expansion. IDs 0x4000..0x4fff expand and select the graph `(u8)p2`, calling `ShowGraph` if it changed. If `p2 & !0x1f == 0x4000000` (the series boxes), it calls `RefreshGraph`.
    /// Returns false in all other cases. Null windows are skipped.
    fn do_win_proc_message(&self, win: &dyn WinInterface, msg: &mut Message) -> bool {
        let Some(w20) = self.win.borrow().clone() else { return false };
        if !w20.is_visible() || msg.msg_type != 3 {
            return false;
        }
        if !::av_advisors::tutorial_system::filter_ui_command_message(msg) {
            return true;
        }
        let show = |s: &RefCell<Option<WinRef>>| {
            if let Some(w) = s.borrow().clone() {
                w.show_window();
            }
        };
        let hide = |s: &RefCell<Option<WinRef>>| {
            if let Some(w) = s.borrow().clone() {
                w.hide_window();
            }
        };
        if msg.p1 != MSG_GRAPH_BUTTON {
            if msg.p1 != MSG_TIME_SCALE_SLIDER || msg.p2 != ID_TIME_SCALE_SLIDER {
                return false;
            }
            let Some(c) = win.get_child_as_recursive(ID_TIME_SCALE_SLIDER.trunc::<u32>(), IID_IGZWINSLIDER) else {
                return false;
            };
            let Some(sl) = as_slider(&*c) else { return false };
            let scale = slider_time_scale(sl.get_value());
            if self.st.borrow().time_scale_index != scale {
                self.set_time_scale(scale);
            }
            return false;
        }
        let cmd = msg.p2;
        if cmd == u64::from(ID_NOTIFY_30) {
            hide(&self.expanded_win);
            show(&self.collapsed_win);
            self.st.borrow_mut().expanded = false;
        } else if cmd == u64::from(ID_NOTIFY_28) {
            hide(&self.collapsed_win);
            show(&self.expanded_win);
            self.st.borrow_mut().expanded = true;
        } else if cmd == u64::from(ID_NOTIFY_BOTH) {
            let expanded = self.st.borrow().expanded;
            self.set_expanded(!expanded);
        } else if cmd >= 0x4000 {
            if cmd <= 0x4fff {
                hide(&self.collapsed_win);
                show(&self.expanded_win);
                self.st.borrow_mut().expanded = true;
                let g = u32::from(cmd.trunc::<u8>());
                self.select_option(g);
                if self.st.borrow().selected_option != g {
                    self.show_graph(g);
                    self.st.borrow_mut().selected_option = g;
                }
            } else if cmd & !0x1f == 0x400_0000 {
                self.refresh_graph();
            }
        }
        false
    }
}

impl MessageTarget2Interface for GraphsViewWinProc {
    /// Handles only `MSG_GRAPHS_VIEW` messages; any other message returns false.
    /// If the graph is present, it refreshes it and invalidates itself and its parents. Returns true.
    fn do_message(&self, msg: &MessageRef) -> bool {
        if msg.get_type() != MSG_GRAPHS_VIEW {
            return false;
        }
        if self.graph_win.borrow().is_none() {
            return true;
        }
        self.refresh_graph();
        let g = self.graph_win.borrow().clone();
        if let Some(g) = g {
            g.invalidate_self_and_parents();
        }
        true
    }
}

/// A line graph whose lines are drawn antialiased.
/// `as_graph` and `as_line_graph` only recognise the av_win library's own types. For this type, use `query_graph`, `query_line_graph` or the `lg` field.
pub struct AntialiasedLineGraph {
    pub lg: av_win::controls::graph::line::WinLineGraph,
}

impl AntialiasedLineGraph {
    /// Constructs the underlying line graph.
    pub fn new() -> Rc<AntialiasedLineGraph> {
        av_win::controls::graph::line::finish_new_line_graph(AntialiasedLineGraph {
            lg: av_win::controls::graph::line::WinLineGraph::new_data(),
        })
    }
}

/// Drop only tears down the underlying line graph (`lg`).
impl Drop for AntialiasedLineGraph {
    fn drop(&mut self) {}
}

impl WinInterface for AntialiasedLineGraph {
    av_win::impl_win_plumbing!(lg.graph.win);
    av_win::impl_graph_win_slots!();

    fn query_interface(&self, iid: u32) -> bool {
        WinInterface::query_interface(&self.lg, iid)
    }
    /// The interface lookup for LineGraphInterface / GraphInterface: the inner WinLineGraph's interfaces (the
    /// class derives from it).
    // The interface objects bound when the line graph was finished are read directly: `lg` shares
    // this object's window registration, so asking it as a window would come back here.
    fn as_line_graph(
        self: std::rc::Rc<Self>,
    ) -> Option<std::rc::Rc<dyn av_win::controls::graph::line::LineGraphInterface>> {
        self.lg.line_iface()
    }
    fn as_graph(self: std::rc::Rc<Self>) -> Option<std::rc::Rc<dyn av_win::controls::graph::GraphInterface>> {
        self.lg.graph.iface().and_then(av_win::controls::graph::GraphIface::get)
    }
    fn init(&self) -> bool {
        av_win::controls::graph::base::init(self)
    }
    fn shutdown(&self) -> bool {
        let f = self.lg.symbol_font.borrow_mut().take();
        drop(f);
        av_win::controls::graph::base::shutdown(self)
    }
}

impl av_win::controls::graph::GraphInterface for AntialiasedLineGraph {
    av_win::impl_graph_plumbing!(lg.graph);

    fn complete_redraw(&self, buf: Option<&Rc<dyn av_win::draw::BufferInterface>>) {
        av_win::controls::graph::base::complete_redraw(self, buf);
    }
    /// Draws an antialiased line with the given thickness, without locking the buffer.
    /// Only a `GBuf` buffer reaches the antialiased drawing. Other buffers fall back to their plain `DrawLine`.
    fn draw_line(
        &self,
        buf: &Rc<dyn av_win::draw::BufferInterface>,
        x1: i32,
        y1: i32,
        x2: i32,
        y2: i32,
        color: u32,
        thickness: u32,
    ) -> bool {
        if let Some(g) = buf.graphic_buffer() {
            return graphic::blt::alpha_draw::draw_line_antialiased(
                &*g,
                x1,
                y1,
                x2,
                y2,
                color,
                thickness.cast_signed(),
                None,
            );
        }
        buf.draw_line(x1, y1, x2, y2, color, thickness)
    }
    fn load_default_fonts(&self) {
        av_win::controls::graph::line::load_default_fonts(self);
    }
    fn draw_ticks(&self, buf: &Rc<dyn av_win::draw::BufferInterface>, axes: u32) {
        av_win::controls::graph::line::draw_ticks(self, buf, axes);
    }
    fn draw_tick_text(&self, buf: &Rc<dyn av_win::draw::BufferInterface>, axes: u32) {
        av_win::controls::graph::line::draw_tick_text(self, buf, axes);
    }
    fn draw_graph_data(&self, buf: &Rc<dyn av_win::draw::BufferInterface>) {
        av_win::controls::graph::line::draw_graph_data(self, buf);
    }
    framework::delegate! { to self.lg;
        fn get_highest_axis_value(&self, axis: u32) -> f32;
        fn get_lowest_axis_value(&self, axis: u32) -> f32;
    }
}

impl av_win::controls::graph::line::LineGraphInterface for AntialiasedLineGraph {
    fn line_graph(&self) -> &av_win::controls::graph::line::WinLineGraph {
        &self.lg
    }
    fn as_line_graph_dyn(&self) -> &dyn av_win::controls::graph::line::LineGraphInterface {
        self
    }
    /// Passes the draw on to the underlying line graph, which calls the overridden `DrawLine` (the antialiased one).
    fn draw_series_line(&self, buf: &Rc<dyn av_win::draw::BufferInterface>, r: &framework::math::Rect, series: u32) {
        use av_win::controls::graph::GraphInterface;
        let (color, thickness) = {
            let info = self.lg.series_info.borrow();
            let Some(i) = info.get(series as usize) else { return };
            (i.color, i.line_thickness)
        };
        self.draw_line(buf, r.left, r.top, r.right, r.bottom, color, thickness);
    }
}

/// Nothing to initialise: the header constants are `const` items in their owning crates.
pub fn graphs_view_win_proc_static_init() {}

#[cfg(test)]
mod tests_b0449 {
    use super::*;

    /// Bug B0449: opening the graphs panel asks the new line graph for its line-graph and graph interfaces. The class derives from the base line graph, which provides them.
    /// An earlier version asked the window it was already inside, because `lg` shares the registration, and recursed until the stack overflowed. The bound interface objects must answer directly.
    #[test]
    fn line_graph_answers_its_graph_interfaces_without_recursing() {
        let g = AntialiasedLineGraph::new();
        assert!(WinInterface::as_line_graph(g.clone()).is_some());
        assert!(WinInterface::as_graph(g.clone()).is_some());
        // An interface the class does not have is None, not a loop either.
        assert!(WinInterface::as_text_edit_win(g).is_none());
    }
}

#[cfg(test)]
mod tests_time_scale_bounds {
    use super::*;

    /// A scale past the end of the table is held at the longest scale, with or without windows
    /// to update, and valid scales are stored as given.
    #[test]
    fn out_of_range_time_scale_is_clamped() {
        let view = GraphsViewWinProc::new(None);
        let last = (TIME_SCALE_TABLE.len() - 1).trunc::<u32>();
        for scale in 0..=last {
            view.set_time_scale(scale);
            assert_eq!(view.st.borrow().time_scale_index, scale);
        }
        for scale in [last + 1, 1000, u32::MAX] {
            view.set_time_scale(scale);
            assert_eq!(view.st.borrow().time_scale_index, last);
        }
    }

    /// Slider positions outside the table map to its nearest end.
    #[test]
    fn slider_values_map_into_the_table() {
        assert_eq!(slider_time_scale(-1), 0);
        assert_eq!(slider_time_scale(i32::MIN), 0);
        assert_eq!(slider_time_scale(3), 3);
        assert_eq!(slider_time_scale(6), 5);
        assert_eq!(slider_time_scale(i32::MAX), 5);
    }
}

#[cfg(test)]
mod state_tests {
    use super::*;

    #[test]
    fn state_is_send_sync() {
        fn ok<T: Send + Sync>() {}
        ok::<GraphsViewState>();
    }

    #[test]
    fn new_panel_starts_expanded_with_option_one() {
        let g = GraphsViewWinProc::new(None);
        let st = g.st.borrow();
        assert!(st.expanded && !st.initialized && !st.is_visible);
        assert_eq!((st.ref_count, st.graph_type, st.selected_option, st.series_count), (0, 0, 1, 0));
        assert!(st.plots.is_empty() && st.plot_enabled.is_empty());
        assert!(g.win.borrow().is_none() && g.graph_win.borrow().is_none());
    }
}
