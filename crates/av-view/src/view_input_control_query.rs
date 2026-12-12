//! All of these are occupant filters with the same base layout: the interface vtable, the serializable interface, and a reference counter.
//! The base behaviour (the interface lookup and the reference count, Write, Read, `GetCLSID`)
//! comes from `::av_lib::occupant_filter`, wired up by the `occupant_filter_com!(T, base, into_rc)`
//! macro, which the filters in other modules also use.
//! The destructors only rewrite the vtables and run the base's teardown. Here the memory belongs to the
//! owner's `Rc`, so there is no `Drop`.
//! Some `is_occupant_included` results carry the occupant pointer in the upper bits of an int.
//! Callers only read the low byte (the bool), so only the bool is returned.
//! Release is replaced by dropping the `Rc` returned by `query_interface`.

use av_api::prelude::RoleLookup;
use av_iface::msg::{self, MessageId, MessageServer2Ext};
use av_iface::prelude::ctx;
use std::cell::{Cell, RefCell};
use std::fmt::Write as _;
use std::rc::Rc;

use ::av_lib::view_input_control::ViewInputControl;
use av_iface::*;
use av_win::controls::text_edit::WinTextEditInterface;
use av_win::win::WinRef;

// The three COM macros moved to av_city (step 3a); avenue re-exports them at its root.

// The occupant types, the stoplight groups and the small filter helpers moved to
// av_city::query_helpers (step 3a: the city's filters use them); callers move in step 6.
pub use ::av_city::query_helpers::*;

// ---------------------------------------------------------------------------------------------

/// HoverQueriableOccupantFilter (sizeof 0x18).
#[derive(Default)]
pub struct HoverQueriableOccupantFilter {
    pub base: OccupantFilter,
}
::av_lib::occupant_filter_com!(HoverQueriableOccupantFilter, base, into_rc);

// The destructor has no body of its own.

pub fn hover_queriable_is_occupant_included(occ: &dyn OccupantInterface) -> bool {
    match occ.get_type() {
        OCCUPANT_TYPE_NETWORK | OCCUPANT_TYPE_BUILDING | OCCUPANT_TYPE_FLORA | OCCUPANT_TYPE_6A11BD2B => true,
        OCCUPANT_TYPE_PROP | OCCUPANT_TYPE_74758926 => {
            let h = occ.as_property_holder().expect("AsPropertyHolder (the original does not test null)");
            h.has_property(PROP_QUERIABLE_HOVER)
        }
        _ => false,
    }
}

impl OccupantFilterInterface for HoverQueriableOccupantFilter {
    fn is_occupant_included(&self, occupant: Option<&Rc<dyn OccupantInterface>>) -> bool {
        hover_queriable_is_occupant_included(&**occ_ref(occupant))
    }
    fn is_occupant_type_included(&self, occupant_type: u32) -> bool {
        self.base.is_occupant_type_included(occupant_type)
    }
    /// Always returns false: no property holder is included.
    fn is_property_holder_included(&self, _a0: Option<&Rc<dyn PropertyHolderInterface>>) -> bool {
        false
    }
}

/// QueriableOccupantFilter (sizeof 0x18).
#[derive(Default)]
pub struct QueriableOccupantFilter {
    pub base: OccupantFilter,
}
::av_lib::occupant_filter_com!(QueriableOccupantFilter, base, into_rc);

// The destructor only runs the base's teardown.

impl OccupantFilterInterface for QueriableOccupantFilter {
    /// Returns false when the occupant has property 0xcaa9ab92. Otherwise it defers to the hover-queriable check, called directly rather than through the vtable.
    fn is_occupant_included(&self, occupant: Option<&Rc<dyn OccupantInterface>>) -> bool {
        let occ = occ_ref(occupant);
        let h = occ.as_property_holder().expect("AsPropertyHolder (the original does not test null)");
        if h.has_property(PROP_NOT_QUERIABLE) {
            return false;
        }
        hover_queriable_is_occupant_included(&**occ)
    }
    fn is_occupant_type_included(&self, occupant_type: u32) -> bool {
        self.base.is_occupant_type_included(occupant_type)
    }
    /// Always returns false: no property holder is included.
    fn is_property_holder_included(&self, _a0: Option<&Rc<dyn PropertyHolderInterface>>) -> bool {
        false
    }
}

/// TrafficQueryOccupantFilter (sizeof 0x18).
#[derive(Default)]
pub struct TrafficQueryOccupantFilter {
    pub base: OccupantFilter,
}
::av_lib::occupant_filter_com!(TrafficQueryOccupantFilter, base, into_rc);

// The destructor has no body of its own.

impl OccupantFilterInterface for TrafficQueryOccupantFilter {
    /// Buildings are always included. Network occupants are included if they match one of the listed types, checked in order and stopping at the first match via `IsOfType`. Everything else is excluded.
    fn is_occupant_included(&self, occupant: Option<&Rc<dyn OccupantInterface>>) -> bool {
        let occ = occ_ref(occupant);
        let t = occ.get_type();
        if t != OCCUPANT_TYPE_NETWORK {
            return t == OCCUPANT_TYPE_BUILDING;
        }
        let Some(net) = qi_network(&**occ) else { return false };
        TRAFFIC_QUERY_NETWORK_TYPES.iter().any(|&n| net.is_of_type(NetworkManager_eNetworkType(n)))
    }
    fn is_occupant_type_included(&self, occupant_type: u32) -> bool {
        self.base.is_occupant_type_included(occupant_type)
    }
    /// Always returns false: no property holder is included.
    fn is_property_holder_included(&self, _a0: Option<&Rc<dyn PropertyHolderInterface>>) -> bool {
        false
    }
}

/// AutomatonOccupantFilter (sizeof 0x18).
#[derive(Default)]
pub struct AutomatonOccupantFilter {
    pub base: OccupantFilter,
}
::av_lib::occupant_filter_com!(AutomatonOccupantFilter, base, into_rc);

// The destructor has no body of its own.

impl OccupantFilterInterface for AutomatonOccupantFilter {
    /// Decides inclusion by type: calls this filter's `is_occupant_type_included` virtually, passing the occupant's `GetType`.
    fn is_occupant_included(&self, occupant: Option<&Rc<dyn OccupantInterface>>) -> bool {
        self.is_occupant_type_included(occ_ref(occupant).get_type())
    }
    fn is_occupant_type_included(&self, occupant_type: u32) -> bool {
        occupant_type == OCCUPANT_TYPE_AUTOMATON_A || occupant_type == OCCUPANT_TYPE_AUTOMATON_B
    }
    /// Always returns false: no property holder is included.
    fn is_property_holder_included(&self, _a0: Option<&Rc<dyn PropertyHolderInterface>>) -> bool {
        false
    }
}

/// StoplightPropOccupantFilter (sizeof 0x18).
#[derive(Default)]
pub struct StoplightPropOccupantFilter {
    pub base: OccupantFilter,
}
::av_lib::occupant_filter_com!(StoplightPropOccupantFilter, base, into_rc);

// The destructor has no body of its own.

impl OccupantFilterInterface for StoplightPropOccupantFilter {
    fn is_occupant_included(&self, occupant: Option<&Rc<dyn OccupantInterface>>) -> bool {
        stoplight_prop_included(&**occ_ref(occupant))
    }
    /// Always returns false: no occupant type is included.
    fn is_occupant_type_included(&self, _a0: u32) -> bool {
        false
    }
    /// Always returns false: no property holder is included.
    fn is_property_holder_included(&self, _a0: Option<&Rc<dyn PropertyHolderInterface>>) -> bool {
        false
    }
}

thread_local! {
    /// The three query strings are static and start out empty.
    pub static GS_QUERY_STRINGS: RefCell<[EngineString; 3]> =
        RefCell::new([EngineString::from_str(""), EngineString::from_str(""), EngineString::from_str("")]);
}

/// Initializes the three query strings to empty and arranges for them to be destroyed at exit. Here they live in the `thread_local` [`GS_QUERY_STRINGS`], and this function only forces that initialization.
pub fn global_sub_i_view_input_control_query() {
    GS_QUERY_STRINGS.with(|_| {});
}

// The query view input control, the legend dialog window proc, the query dialog window proc,
// the query message filter (sheet R7-O0-07a).
//
// Unlike the original game, the view input control interface methods stay as inherent methods
// (as in the other view input controls of avenue). Unlike the original game, the destructors only
// rewrite vtables: the memory belongs to the owner's `Rc` and what they release becomes the drop of
// the fields. Unlike the original game, the interface lookup methods return whether they accept the IID
// (with the original's AddRef); the subobject returned is the object itself.
//

/// IID of MessageTarget2Interface accepted by `query_interface`.
pub const IID_IGZ_MESSAGE_TARGET2: u32 = 0x4522_94aa;
/// IID of WinProcInterface.
pub const IID_IGZ_WIN_PROC: u32 = 0x22e8_5d8e;
/// Type of the message the mouse-tip callback posts to the control itself.
pub const MSG_QUERY_MOUSE_TIP: u32 = <msg::QueryMouseTip as MessageId>::ID;
/// Legend button read when collecting traffic info for network occupants.
pub const LEGEND_BUTTON_TRAFFIC_TOGGLE: u32 = 0xebb0_f666;
/// Group of the query's text labels.
pub const QUERY_TEXT_GROUP: u32 = 0xea55_24eb;
/// Boolean property of a lot's occupants that the highlight-state setter highlights.
pub const PROP_QUERY_HIGHLIGHT: u32 = 0x6a95_e503;
/// ID of the cursor text that the tip setter clears.
pub const QUERY_CURSOR_TEXT: u32 = 0x2a45_6cb1;

/// Short name for a developer type. Returns an empty string for ids outside the table.
pub fn developer_short_name(ty: u32) -> &'static str {
    match ty {
        0x1010 => "R$",
        0x1020 => "R$$",
        0x1030 => "R$$$",
        0x3110 => "Cs$",
        0x3120 => "Cs$$",
        0x3130 => "Cs$$$",
        0x3320 => "Co$$",
        0x3330 => "Co$$$",
        0x4100 => "Ir",
        0x4200 => "Id",
        0x4300 => "Im",
        0x4400 => "Ih",
        _ => "",
    }
}

/// Reads the property's value as a bool, using the value's bool accessor.
fn property_bool_07a(h: Option<&Rc<dyn PropertyHolderInterface>>, id: u32) -> Option<bool> {
    let p = h.and_then(|h| h.get_property(id))?;
    let mut out = false;
    (p.get_property_value().get_val_bool(&mut out) & 0xff != 0).then_some(out)
}

/// Query-type enum for the control, represented as i32.
pub type EQueryType = i32;

/// Plain-data members of [`ViewInputControlQuery`]; `Send + Sync`.
#[derive(Debug, Clone)]
pub struct QueryControlState {
    /// A rectangle of integers.
    pub query_rect: [i32; 4],
    pub tip_enabled: u8,
    pub last_pos_x_bits: i32,
    pub last_pos_y_bits: i32,
    pub last_pos_z_bits: i32,
    pub hover_found: u8,
    /// The query type.
    pub query_type: EQueryType,
    pub tip_delay_ms: u32,
    pub route_mode: i32,
}

const _: fn() = || {
    fn ok<T: Send + Sync>() {}
    ok::<QueryControlState>();
};

/// cSC4ViewInputControlQuery (sizeof 0xf8). Offsets from tools/sc4skel.py.
pub struct ViewInputControlQuery {
    pub base: ViewInputControl,
    /// The occupant under the mouse.
    pub occupant: RefCell<Option<Rc<dyn OccupantInterface>>>,
    pub saved_highlight: Cell<i32>,
    /// The message target, put there by the owner: the port does not have the subobject.
    pub target: RefCell<Option<framework::message2::TargetRef>>,
    /// The callout box of the tip.
    pub tip: RefCell<Option<Rc<dyn av_iface::ui_api::WinCalloutBoxInterface>>>,
    /// The legend window.
    pub legend: RefCell<Option<Rc<dyn WinInterface>>>,
    /// The minimized legend window.
    pub legend_min: RefCell<Option<Rc<dyn WinInterface>>>,
    /// The callback timer.
    pub timer: av_win::rz::CallbackTimer,
    pub mouse_down: Cell<u8>,
    pub terrain_query_enabled: Cell<u8>,
    pub path_view: RefCell<Option<Rc<QueryPathView>>>,
    /// Self handle: the `this` of the Rc (Rust). The Init/OnMouseMove slots are interface methods the
    /// game calls through `&dyn ViewInputControlInterface` that need `&Rc<Self>` (`new_rc` sets it).
    pub me: RefCell<std::rc::Weak<Self>>,
    st: RefCell<QueryControlState>,
}

plain_state_accessors!(ViewInputControlQuery, st, {
    /// A rectangle of integers.
    query_rect / put_query_rect: [i32; 4],
    tip_enabled / put_tip_enabled: u8,
    last_pos_x_bits / put_last_pos_x_bits: i32,
    last_pos_y_bits / put_last_pos_y_bits: i32,
    last_pos_z_bits / put_last_pos_z_bits: i32,
    hover_found / put_hover_found: u8,
    /// The query type.
    query_type / put_query_type: EQueryType,
    tip_delay_ms / put_tip_delay_ms: u32,
    route_mode / put_route_mode: i32,
});

impl ViewInputControlQuery {
    /// Builds the control: the base is initialized, the cached-state and timer fields are cleared, a flag starts at 1, the zero vector starts at zero, and the query type and `fd0` are stored. Two fields start at 0 and one at 3.
    pub fn new(query_type: EQueryType, fd0: u32) -> Self {
        Self {
            st: RefCell::new(QueryControlState {
                query_rect: [0; 4],
                tip_enabled: 1,
                last_pos_x_bits: 0,
                last_pos_y_bits: 0,
                last_pos_z_bits: 0,
                hover_found: 0,
                query_type: query_type,
                tip_delay_ms: fd0,
                route_mode: 3,
            }),
            base: ViewInputControl::new(),
            occupant: RefCell::new(None),
            saved_highlight: Cell::new(0),
            target: RefCell::new(None),
            tip: RefCell::new(None),
            legend: RefCell::new(None),
            legend_min: RefCell::new(None),
            timer: av_win::rz::CallbackTimer::new(),
            mouse_down: Cell::new(0),
            terrain_query_enabled: Cell::new(0),
            path_view: RefCell::new(None),
            me: RefCell::new(std::rc::Weak::new()),
        }
    }

    /// Creates the control inside an `Rc` that can hand out a reference to itself. The init and mouse-move handlers pass that handle to the window proc and the timer.
    pub fn new_rc(query_type: EQueryType, fd0: u32) -> Rc<Self> {
        let q = Rc::new(Self::new(query_type, fd0));
        *q.me.borrow_mut() = Rc::downgrade(&q);
        // The message-target subobject points back at the control weakly, the same way the zone control
        // does. Init's AddNotification needs it.
        let t = crate::view_input_control_zone::weak_control_target(&q, |t, m| t.me_rc().do_message(m));
        *q.target.borrow_mut() = Some(t);
        q
    }

    fn me_rc(&self) -> Rc<Self> {
        self.me.borrow().upgrade().expect("cSC4ViewInputControlQuery built with new_rc")
    }

    /// Increments the reference count.
    pub fn add_ref(&self) -> u32 {
        self.base.add_ref()
    }

    /// Decrements the reference count when it is at least 2. Otherwise runs the final-release hook and returns 0. `final_release` is the object's final-release hook.
    pub fn release(&self, final_release: impl FnOnce()) -> u32 {
        self.base.release_with(final_release)
    }

    /// Answers the message-target interface (IID 0x452294aa) or the value 1 with the message-target subobject, and answers IID 0xc6bb8345 with this object. Each successful answer adds a reference and returns true. Any other IID returns false and leaves the output untouched.
    pub fn query_interface(&self, iid: u32) -> bool {
        if iid != IID_IGZ_MESSAGE_TARGET2 && iid != framework::object::IID_OBJECT && iid != IID_VIEW_INPUT_CONTROL {
            return false;
        }
        self.add_ref();
        true
    }

    /// Always returns false: key presses are not handled here.
    pub fn on_key_down(&self, _vkey: u32, _modifiers: u32) -> bool {
        false
    }

    /// Does nothing unless both the legend and the minimized window exist.
    /// Minimizing hides the legend (the flag is ignored), shows the minimized window and moves it to (`legend.GetR()` - `minimized.GetW()`, `legend.GetT()`).
    /// Restoring shows the legend and hides the minimized window.
    pub fn set_legend_minimized(&self, minimized: bool) {
        let (Some(l), Some(m)) = (self.legend.borrow().clone(), self.legend_min.borrow().clone()) else {
            return;
        };
        if !minimized {
            l.show_window();
            m.hide_window();
            return;
        }
        l.hide_window();
        m.show_window();
        let x = l.get_r().wrapping_sub(m.get_w());
        let y = l.get_t();
        m.win_move_to(x, y);
    }

    /// Writes the occupant's text into the first string, taken from property 0x899afbad, else from `LoadExemplarString` of 0x8a416a99, else from property 0x20 (name).
    pub fn get_prop_occupant_summary_info(&self, s: &mut EngineString, _s2: &mut EngineString) -> bool {
        occupant_summary(&*self.occupant(), s)
    }

    /// Uses the same lookup as the property occupant summary, with the same IDs in the same order.
    pub fn get_flora_occupant_summary_info(&self, s: &mut EngineString, _s2: &mut EngineString) -> bool {
        occupant_summary(&*self.occupant(), s)
    }

    fn occupant(&self) -> Rc<dyn OccupantInterface> {
        self.occupant.borrow().clone().expect("+0x48 cISC4Occupant (the original does not test)")
    }

    /// Casts the occupant to a network occupant (interface 0xa821ef94); returns false if the cast fails.
    /// The title is the LTEXT name for the first type check that passes, tried in the order 0,1,2,3,7,6,8,9,10,11,12, paired with one of the tables [`TRAFFIC_TABLE_A`]/[`TRAFFIC_TABLE_B`]/[`TRAFFIC_TABLE_C`].
    /// For each row up to id 0, gets the traffic edge density at the cell from `GetBoundingCityCells` (as u8), the type and the legend's button 0xebb0f666. Each non-zero density appends '%s: %d' (name, density) to the second string, separated by newlines.
    /// If no row matched, the second string is set to LTEXT 0x2baab5c0.
    /// Always returns true; callers ignore the return value.
    pub fn get_network_occupant_traffic_info(&self, title: &mut EngineString, info: &mut EngineString) -> bool {
        let occ = self.occupant();
        let Some(net) = qi_network(&*occ) else { return false };
        let ts = ctx().try_traffic_sim();
        let toggle = match self.legend.borrow().as_ref() {
            Some(w) => av_win::controls::utils::get_button_toggle_state(w.as_win(), LEGEND_BUTTON_TRAFFIC_TOGGLE),
            None => panic!("+0x70 legend (the original does not test)"),
        };
        let mut cells = GridRect::<i32>::default();
        occ.get_bounding_city_cells(&mut cells);
        let ty = |t: u32| net.is_of_type(NetworkManager_eNetworkType(t));
        let pick: Option<(u32, &[(u32, u32)])> = if ty(0) {
            Some((0x6a55_89d4, &TRAFFIC_TABLE_A))
        } else if ty(1) {
            Some((0x4a55_89f3, rail_traffic_table()))
        } else if ty(2) {
            Some((0xaa55_89fb, &TRAFFIC_TABLE_A))
        } else if ty(3) {
            Some((0x8a55_8a04, &TRAFFIC_TABLE_A))
        } else if ty(7) {
            Some((0x8a55_8a10, &TRAFFIC_TABLE_C))
        } else if ty(6) {
            Some((0x8b8c_5cd0, &TRAFFIC_TABLE_A))
        } else if ty(8) {
            Some((0x8b8c_5cbd, &TRAFFIC_TABLE_A))
        } else if ty(9) {
            Some((0x0be0_9ca2, &TRAFFIC_TABLE_A))
        } else if ty(10) {
            Some((0x4bd9_fdd8, &TRAFFIC_TABLE_A))
        } else if ty(11) {
            Some((0xcbe0_9c9b, &TRAFFIC_TABLE_A))
        } else if ty(12) {
            Some((0x2be0_9c9e, &TRAFFIC_TABLE_A))
        } else {
            None
        };
        if let Some((title_id, table)) = pick {
            set_text(title, &crate::app_statics::sl_string_load(QUERY_TEXT_GROUP, title_id, true).unwrap_or_default());
            let ts = ts.expect("SL::spTrafficSim (the original does not test)");
            for &(travel, name_id) in table.iter().take_while(|e| e.1 != 0) {
                let d = ts.get_traffic_edge_density_at(
                    cells.x1.trunc::<u16>(),
                    cells.y1.trunc::<u16>(),
                    TrafficSimulator_TravelType(travel),
                    toggle,
                );
                let n = edge_density_total(&d);
                if n == 0 {
                    continue;
                }
                let name = crate::app_statics::sl_string_load(QUERY_TEXT_GROUP, name_id, true).unwrap_or_default();
                let line = format!("{name}: {n}");
                let mut s = info.as_str().to_string();
                if !s.is_empty() {
                    s.push('\n');
                }
                s.push_str(&line);
                set_text(info, &s);
            }
        }
        if info.as_str().is_empty() {
            set_text(
                info,
                &crate::app_statics::sl_string_load(QUERY_TEXT_GROUP, 0x2baa_b5c0, true).unwrap_or_default(),
            );
        }
        true
    }

    /// Does nothing without the message service.
    /// Otherwise posts a standard message of type 0x0a456d95 to the message target of the control passed as the timer's data.
    pub fn mouse_tip_callback(target: &framework::message2::TargetRef) {
        let Some(ms2) = sl_ms2() else { return };
        let m: framework::message2::MessageRef = framework::message2::StandardMessage::with_type(MSG_QUERY_MOUSE_TIP);
        ms2.general_message_post_to_target(&m, target);
    }

    /// Does nothing without an occupant.
    /// Otherwise gets the occupant's lot from the lot manager (nothing if there is none), takes a reference and lists the lot's occupants.
    /// Calls SetHighlight(state, false) on each occupant whose bool property 0x6a95e503 is true.
    /// Returns the list through the occupant manager and releases the lot reference.
    pub fn set_highlight_state(&self, state: i32) {
        let Some(occ) = self.occupant.borrow().clone() else { return };
        let lm = ctx().lot_manager();
        let Some(lot) = lm.get_occupant_lot(Some(&occ)) else { return };
        let mut list: Vec<Rc<dyn OccupantInterface>> = Vec::new();
        lot.get_lot_occupants(&mut list);
        for o in &list {
            let b = property_bool_07a(o.as_property_holder().as_ref(), PROP_QUERY_HIGHLIGHT).unwrap_or(false);
            if b {
                o.set_highlight(state, false);
            }
        }
        ctx().occupant_manager().release_occupant_list(&mut list);
        drop(lot);
    }

    /// If the title or text is non-empty, sets them on the tip. If the tip is already visible, returns that.
    /// Otherwise moves the tip to the cursor position relative to the view and shows it.
    /// If both are empty, clears the view's cursor text (0x2a456cb1) and hides the tip.
    /// Returns the bool result of each visibility call, not the raw return value.
    /// A null title with non-empty text panics.
    pub fn set_tip(&self, title: Option<&EngineString>, text: Option<&EngineString>) -> bool {
        let non_empty = |s: Option<&EngineString>| s.is_some_and(|s| !s.as_str().is_empty());
        let tip = || self.tip.borrow().clone().expect("+0x68 cISC4WinCalloutBox (the original does not test)");
        let tip_win = |t: &Rc<dyn av_iface::ui_api::WinCalloutBoxInterface>| {
            t.as_igz_win().expect("cISC4WinCalloutBox::AsIGZWin (the original does not test)")
        };
        if non_empty(title) || non_empty(text) {
            let t = tip();
            t.set_title(title.expect("SetTitle(*nullptr) in the original"));
            t.set_text(text.expect("SetText(*nullptr) in the original"));
            if tip_win(&t).is_visible() {
                return true;
            }
            let wm = av_win::services::wm().expect("RZ::WM()");
            let (x, y) = wm.get_cursor_relative_position(&self.view3d_win());
            t.set_point_of_interest(&IntPoint { x, y });
            return tip_win(&t).show_window();
        }
        self.view3d().clear_cursor_text(QUERY_CURSOR_TEXT);
        tip_win(&tip()).hide_window()
    }

    /// Does nothing without a lot in the cell.
    /// Otherwise, for each (type, fraction) from the cell's occupancy, in type order, it writes the type's short name (empty if the type is not in the table), the developer's name, the lot's available capacity for the subtype (low 16 bits only) and the cell's desirability (always read as a short).
    /// Capacity 0 gives d = 0; otherwise d = desirability / 100. d is clamped to [0, 1].
    /// Appends '%s %.0f%% (%.0f%%), ' with fraction*100 and d*100.
    /// Always ends with a newline, even for an empty map.
    pub fn describe_population(x: i32, z: i32, s: &mut EngineString) {
        let lm = ctx().lot_manager();
        let Some(lot) = lm.get_lot(x, z, false) else { return };
        let mut map = std::collections::BTreeMap::new();
        lot.get_occupancy_by_type(&mut map);
        for (&ty, pct) in &map {
            let frac = pct.0;
            let name = developer_short_name(ty);
            let bds = ctx().building_development_sim();
            let dev = bds
                .get_developer_by_type(BuildingDevelopmentSimulator_DeveloperType(ty))
                .expect("GetDeveloper null (the original does not test)");
            let sub = dev.get_sub_type();
            let cap = lot
                .get_available_capacity(BuildingDevelopmentSimulator_DeveloperType(sub.cast_unsigned()), false)
                .trunc::<u16>();
            let des = dev.get_desirability_map().expect("+0x68 null (the original does not test)").get_cell_value(x, z)
                as i16;
            let d = if cap != 0 { i32::from(des).to_f32_lossy() / 100.0f32 } else { 0.0f32 };
            // maxss %xmm0, %xmm1 with xmm1 = 0; minss %xmm1, %xmm2 with xmm2 = 1.
            let d = if 0.0f32 > d { 0.0f32 } else { d };
            let d = if 1.0f32 < d { 1.0f32 } else { d };
            let a = f64::from(frac * 100.0f32);
            let b = f64::from(d * 100.0f32);
            s.append(&format!("{name} {a:.0}% ({b:.0}%), "));
        }
        s.append("\n");
    }

    fn view3d(&self) -> Rc<dyn View3DWinInterface> {
        self.base.view3d.borrow().clone().expect("+0x28 SL::spView3D (the original does not test)")
    }

    fn view3d_win(&self) -> Rc<dyn WinInterface> {
        self.view3d().as_igz_win().expect("cISC4View3DWin::AsIGZWin (the original does not test)")
    }

    /// Returns true if already initialized.
    /// Sets the cursor ID to 0xcb8d5b54 for type 1, otherwise 0x816d7f74, and the flag to
    /// 0xc7af928e | (type == 1).
    /// Runs the base init. With the message service, registers [`QUERY_NOTIFICATIONS`].
    /// Sets the timer callback to `MouseTipCallback`, enables the timer flag, and copies the
    /// view's terrain-query flag.
    /// Creates the tip as a callout box with text and title styles, sets its avoidance rect to
    /// (-40,-40,40,40), and makes it a hidden child of the view.
    /// Only for type 1: finds the legend (0x0bb0f5e7) and minimized window (0x6bb92bca) in the
    /// script window (group 0x96a006b0, id 0x6bb92bcb). Each is moved to be a child of the
    /// view, given the legend window proc and brought to the front.
    /// The legend goes to (view width - 2 - its width, 2) and is shown; the minimized window goes
    /// to (legend right - its width, legend top) and stays hidden.
    /// The script window is removed from the view at the end.
    /// Takes `&Rc<Self>` because the window proc and timer keep a weak handle to the control.
    pub fn init(self: &Rc<Self>) -> bool {
        if self.base.initialized.get() {
            return true;
        }
        let one = self.query_type() == 1;
        self.base.id.set(0xc7af_928e | u32::from(one));
        self.base.cursor_id.set(if one { 0xcb8d_5b54 } else { 0x816d_7f74 });
        self.base.init();
        if let Some(ms2) = sl_ms2() {
            let t = self.target.borrow().clone().expect("+0x40 cIGZMessageTarget2 (placed by the owner)");
            QUERY_NOTIFICATIONS.add(&*ms2, &t);
        }
        let me = Rc::downgrade(self);
        self.timer.set_callback_function(Some(Box::new(move || {
            let t = me.upgrade().and_then(|q| q.target.borrow().clone());
            if let Some(t) = t {
                Self::mouse_tip_callback(&t);
            }
        })));
        self.put_tip_enabled(1);
        let view = self.view3d();
        self.terrain_query_enabled.set(u8::from(view.get_terrain_query_enabled()));
        let callout: Rc<dyn av_iface::ui_api::WinCalloutBoxInterface> =
            ::av_advisors::win_callout_box::WinCalloutBox::new();
        *self.tip.borrow_mut() = Some(callout.clone());
        callout.set_text_font_style(0xa85f_1a83);
        callout.set_title_font_style(0x0a52_f5c6);
        callout.set_avoidance_rect(&IntRect::new(-40, -40, 40, 40));
        let cw = callout.as_igz_win().expect("cSC4WinCalloutBox::AsIGZWin");
        cw.hide_window();
        let vw = self.view3d_win();
        vw.child_add(&cw);
        if !one {
            return true;
        }
        let key = av_iface::iface::ResourceKey { type_id: 0, group_id: 0x96a0_06b0, instance_id: 0xabb0_120f };
        let Some(script) = crate::app_statics::create_window_from_script_iid(&key, &vw, 0x6bb9_2bcb, IID_IGZ_WIN)
        else {
            return true;
        };
        let proc_ =
            Rc::new(LegendDialogWinProc { ref_count: Cell::new(1), query: RefCell::new(Some(Rc::downgrade(self))) });
        let legend = script.get_child_as(0x0bb0_f5e7, IID_IGZ_WIN);
        *self.legend.borrow_mut() = legend.clone();
        let legend_min = script.get_child_as(0x6bb9_2bca, IID_IGZ_WIN);
        *self.legend_min.borrow_mut() = legend_min.clone();
        if let Some(l) = &legend {
            script.child_remove(l);
            self.view3d_win().child_add(l);
            let x = self.view3d_win().get_w() - 2 - l.get_w();
            l.win_move_to(x, 2);
            av_win::controls::set_win_proc(l, Some(proc_.clone() as Rc<dyn av_win::win::WinProcInterface>));
            l.pull_to_front();
            l.show_window();
        }
        if let Some(m) = &legend_min {
            script.child_remove(m);
            self.view3d_win().child_add(m);
            let l = legend.as_ref().expect("+0x70 legend (the original does not test)");
            let x = l.get_r() - m.get_w();
            m.win_move_to(x, l.get_t());
            av_win::controls::set_win_proc(m, Some(proc_.clone() as Rc<dyn av_win::win::WinProcInterface>));
            m.pull_to_front();
            m.hide_window();
        }
        self.view3d_win().child_delete(&script);
        true
    }

    /// Returns true if not initialized.
    /// Clears the view's cursor text (0x2a456cb1). The tip leaves the view and is released.
    /// The legend and minimized window lose their window proc, leave the view and are released. The path view leaves the renderer.
    /// If an occupant is held: unhighlights it, clears the highlight state, clears the occupant field and releases it.
    /// Removes the six query notifications. If the timer is running, clears its flag and stops it.
    /// Then runs the base shutdown.
    pub fn shutdown(&self) -> bool {
        if !self.base.initialized.get() {
            return true;
        }
        // A query card does not outlive the tool, as the modal dialog cannot.
        Self::end_query_card();
        self.view3d().clear_cursor_text(0x2a45_6cb1);
        let callout = self.tip.borrow().clone();
        if let Some(c) = callout {
            if let Some(w) = c.as_igz_win() {
                self.view3d_win().child_delete(&w);
            }
            self.tip.borrow_mut().take();
        }
        for slot in [&self.legend, &self.legend_min] {
            let w = slot.borrow().clone();
            let Some(w) = w else { continue };
            av_win::controls::set_win_proc(&w, None);
            self.view3d_win().child_delete(&w);
            slot.borrow_mut().take();
        }
        let pv = self.path_view.borrow().clone();
        if let Some(pv) = pv {
            remove_path_view(&pv);
            // Clears the path view and drops it.
            self.path_view.borrow_mut().take();
        }
        let occ = self.occupant.borrow().clone();
        if let Some(occ) = occ {
            occ.set_highlight(self.saved_highlight.get(), false);
            self.set_highlight_state(0);
            self.saved_highlight.set(0);
            self.occupant.borrow_mut().take();
        }
        if let Some(ms2) = sl_ms2() {
            let t = self.target.borrow().clone().expect("+0x40 cIGZMessageTarget2 (placed by the owner)");
            QUERY_NOTIFICATIONS.remove(&*ms2, &t);
        }
        if self.timer.is_running() {
            self.put_tip_enabled(0);
            self.timer.stop();
        }
        self.base.shutdown();
        true
    }

    /// Casts the occupant to a network occupant; a failed cast releases the occupant and returns false.
    /// The title is the LTEXT (0xea5524eb) for the first type check that passes, tried in the order 2,8,12,0,1,10,11,9,3,4,7,6. If none passes, the string is unchanged.
    /// For pipes (type 4) with debug queries enabled, the second string gets 'Distressed Pipes: %d / %d' followed by a newline, from the distressed and total pipe counts.
    pub fn get_network_occupant_summary_info(&self, s: &mut EngineString, s2: &mut EngineString) -> bool {
        let occ = self.occupant();
        let Some(net) = qi_network(&*occ) else { return false };
        const ORDER: [(u32, u32); 12] = [
            (2, 0xaa55_89fb),
            (8, 0x8b8c_5cbd),
            (12, 0x2be0_9c9e),
            (0, 0x6a55_89d4),
            (1, 0x4a55_89f3),
            (10, 0x4bd9_fdd8),
            (11, 0xcbe0_9c9b),
            (9, 0x0be0_9ca2),
            (3, 0x8a55_8a04),
            (4, 0x0a55_8a0a),
            (7, 0x8a55_8a10),
            (6, 0x8b8c_5cd0),
        ];
        for (ty, id) in ORDER {
            if !net.is_of_type(NetworkManager_eNetworkType(ty)) {
                continue;
            }
            set_text(s, &crate::app_statics::sl_string_load(QUERY_TEXT_GROUP, id, true).unwrap_or_default());
            if ty == 4 && is_debug_query_enabled() {
                let p = ctx().plumbing_sim();
                let d = p.get_num_distressed_pipes();
                let n = p.get_num_pipes();
                set_text(s2, &format!("Distressed Pipes: {d} / {n}\n"));
            }
            break;
        }
        false
    }

    /// Uses the cell at the lot's center to find the zone type.
    /// A lot without a building: among the developer types for that zone (zones 1..9, see [`ZONE_DEVELOPER_TYPES`]), picks the one with the highest estimated desirability (short). Ties go to the highest active demand value (int) of the source demand. Both searches start at -1000.
    /// A lot with a building: returns the developer for the building profile's purpose and wealth.
    pub fn find_best_developer(lot: &dyn LotInterface) -> Option<Rc<dyn GrowthDeveloperInterface>> {
        let mut c = [0f32; 3];
        lot.get_center(&mut c);
        let (mut x, mut z) = (0, 0);
        ctx().city().position_to_cell(c[0], c[2], &mut x, &mut z);
        let zone = ctx().zone_manager().get_zone_type(x, z);
        let building = lot.get_building_type(false);
        let bds = ctx().building_development_sim();
        if building != 0 {
            let profile = bds.get_building_profile(building.cast_unsigned());
            let wealth = Self::get_building_wealth(lot);
            let purpose = building_profile_purpose(&profile);
            if purpose == 0 {
                return None;
            }
            let t = bds.get_developer_type(BuildingOccupant_PurposeType(purpose), BuildingOccupant_WealthType(wealth));
            return bds.get_developer_by_type(t);
        }
        let idx = zone.wrapping_sub(1).cast_unsigned();
        if idx > 8 {
            return None;
        }
        let mut best_desire = -1000i32;
        let mut best_demand = -1000i32;
        let mut best = None;
        for &t in ZONE_DEVELOPER_TYPES[idx as usize].iter().take_while(|&&t| t != 0) {
            let dev = bds
                .get_developer_by_type(BuildingDevelopmentSimulator_DeveloperType(t))
                .expect("GetDeveloper (the original does not test)");
            let desire = i32::from(dev.estimate_desirability(x, z).trunc::<i16>());
            let demand = dev.get_source_demand().expect("GetSourceDemand (the original does not test)");
            let d = demand.query_active_demand_value().trunc_sat::<i32>();
            if best_desire < desire || (best_desire == desire && best_demand < d) {
                best_demand = d;
                best = Some(dev);
                best_desire = desire;
            }
        }
        best
    }

    /// See [`Self::get_building_wealth_07c`].
    pub fn get_building_wealth(lot: &dyn LotInterface) -> u32 {
        Self::get_building_wealth_07c(lot)
    }
}

/// The six messages registered on init and removed on shutdown, in order.
pub const QUERY_NOTIFICATIONS: msg::Subscriptions = msg::subscriptions![
    msg::QueryMouseTip,
    msg::Msg0a456d96,
    msg::CityPreShutdown,
    msg::ViewChanged,
    msg::Daily,
    msg::ViewDirty,
];

/// IID requested from CreateWindowFromScript/GetChildAs in Init (0x22ba0121).
pub const IID_IGZ_WIN: u32 = 0x22ba_0121;

/// Developer types for zone types 1..9, used by [`find_best_developer`]. Each list ends with 0.
pub const ZONE_DEVELOPER_TYPES: [&[u32]; 9] = [
    &[0x1010, 0x1020, 0x1030, 0],
    &[0x1010, 0x1020, 0x1030, 0],
    &[0x1010, 0x1020, 0x1030, 0],
    &[0x3110, 0x3120, 0x3130, 0x3320, 0x3330, 0],
    &[0x3110, 0x3120, 0x3130, 0x3320, 0x3330, 0],
    &[0x3110, 0x3120, 0x3130, 0x3320, 0x3330, 0],
    &[0x4100, 0],
    &[0x4400, 0x4300, 0],
    &[0x4200, 0x4400, 0x4300, 0],
];

/// The first u32 of the profile (`*GetBuildingProfile(t)`, the purpose), read in `FindBestDeveloper`.
fn building_profile_purpose(p: &BuildingOccupant_BuildingProfile) -> u32 {
    p.purpose
}

/// Valid connection cell (checked without a city) with a matching connection: writes '-> %s ' with the name of the city on the other side.
/// Without a city: writes 'No Region'.
pub fn write_connection_info(ty: NeighborsSimulator_ConnectionType, x: i32, z: i32) {
    let ns = ctx().neighbors_sim();
    if !::av_sim::neighbors_simulator::NeighborsSimulator::is_valid_connection_cell(x, z, None) {
        return;
    }
    if ns.find_connection(ty, x, z).is_none() {
        return;
    }
    let mut name = EngineString::from_str("No Region");
    if let Some(city) = ns.find_city_on_other_side_of_connection(x, z) {
        city.get_city_name(&mut name);
    }
    query_debug_output(&format!("-> {} ", name.as_str()));
}

/// Writes the prefix '|   ' and a header of the 13 columns.
/// For each result 0..27, writes the outcome string right-aligned to 33 characters, then the 13 counts ('%6d ', or '     . ' for zero).
/// A short vector panics.
pub fn write_outcome_stats(rec: &::av_sim::tract_developer::GrowthAttempt) {
    let prefix = "|   ";
    query_debug_output(&format!("{prefix}\n"));
    query_debug_output(&format!(
        "{prefix}{:>33} _Grow_ _TOA__ _LPLC_ _LCLE_ _LCLA_ _LCLS_ _Bld__ _ILCS_ _ILS__ _IAL__ __PB__ _ILCC_ _IBC__\n",
        ""
    ));
    for i in 0..=27usize {
        let mut s = EngineString::new();
        outcome_string(i.trunc::<i32>(), &mut s);
        query_debug_output(&format!("{prefix}{:>33} ", s.as_str()));
        for col in 0..13 {
            let v = rec.outcome_counters[col][i];
            if v == 0 {
                query_debug_output("     . ");
            } else {
                query_debug_output(&format!("{:>6} ", v.cast_signed()));
            }
        }
        query_debug_output("\n");
    }
}

// =============================================================================================
// Fichas R8-O0-09a/b/c.
// =============================================================================================

/// The four pollution labels used when describing desirability.
pub const POLLUTION_NAMES: [&str; 4] = ["Air", "Water", "Garbage", "Radiation"];

/// The concrete GrowthDeveloper behind a GrowthDeveloperInterface (the original reads the fields
/// straight from the pointer `GetDeveloper` returns): the class's own face, see
/// `av_sim::growth_developer::IID_PORT_GROWTH_DEVELOPER`.
fn concrete_developer(d: &Rc<dyn GrowthDeveloperInterface>) -> Rc<::av_sim::growth_developer::GrowthDeveloper> {
    ::av_sim::growth_developer::GrowthDeveloper::concrete(d).expect("cSC4GrowthDeveloper concrete")
}

/// spCommercialSim->GetProximityMap(type) (slot 5) as the grid: the av_iface trait only gives the
/// address, so it goes through the concrete simulator (the same shortcut as `av-sim/src/growth_developer.rs`).
fn commercial_proximity_map_09a(t: u32) -> Option<Rc<dyn SimGridInterface<u8>>> {
    let sim = ctx().commercial_sim();
    ::av_sim::commercial_simulator::CommercialSimulator::concrete(&sim)?.proximity_map(t)
}

/// Formats the julian day as a date string using the framework's date formatting.
fn date_string_09a(jday: u32, fmt: u32) -> EngineString {
    let mut s = EngineString::new();
    framework::date::JulianDate::from_jday(jday).date_string(&mut s, fmt);
    s
}

impl ViewInputControlQuery {
    /// Writes the desirability equation for the type at the cell: the developer's base value and curves.
    /// Each term with a curve writes 'f(value): (int)curve(value)'; a term without a curve writes '(disabled)'. Entries match [`estimate_desirability`], but park and landmark are read as signed 16-bit, trip length 0 becomes 255, and floats print with one decimal.
    /// Then writes the tract's capacity value and, if the day of the last matching key (developer, tract, 1..8) is recent (today minus that day is below the threshold, unsigned), a lockdown line.
    /// Finally writes the grids per tract. The sum is an int that wraps.
    pub fn write_desirability_equation(x: i32, z: i32, ty: BuildingDevelopmentSimulator_DeveloperType) {
        let bds = ctx().building_development_sim();
        let dev_rc = bds.get_developer_by_type(ty).expect("GetDeveloper (the original does not test)");
        let dev = concrete_developer(&dev_rc);
        let dev = &*dev;
        let dmap = dev.desirability_map.borrow().clone().expect("+0x1f8 (the original does not test)");
        let shift = dmap.get_tract_shift();
        let (tx, tz) = (x >> shift, z >> shift);
        let mut v = dev.base_desirability.get();
        query_debug_output(&format!("|   desirability = base value: {v}\n"));
        let term = |c: &RefCell<Option<Box<ResponseCurve>>>, x: f32| -> i32 {
            cvtt_i32_07b(curve_output_07b(c.borrow().as_ref().unwrap(), x))
        };
        let lv = || ctx().land_value_sim();
        if dev.land_value_curve.borrow().is_none() {
            query_debug_output("|   + land value effect (disabled)\n");
        } else {
            let g = if dev.use_intrinsic_land_value.get() == 0 {
                lv().get_total_land_value_map()
            } else {
                lv().get_intrinsic_land_value_map()
            };
            let val = g.expect("land value grid (the original does not test it)").get_cell_value(x, z);
            let r = term(&dev.land_value_curve, f32::from(val));
            query_debug_output(&format!("|   + land value effect, f(value: {val}): {r}\n"));
            v = v.wrapping_add(r);
        }
        if dev.slope_curve.borrow().is_none() {
            query_debug_output("|   + slope effect (disabled)\n");
        } else {
            let val = lv().get_slope_map().expect("slope map (the original does not test)").get_cell_value(x, z);
            let r = term(&dev.slope_curve, val);
            query_debug_output(&format!("|   + slope effect, f(value: {}): {r}\n", cfmt_f_07b(f64::from(val), 1)));
            v = v.wrapping_add(r);
        }
        let res = || ctx().residential_sim();
        for (c, w, name) in [
            (&dev.residential_proximity_curve_1, 1u32, "R$"),
            (&dev.residential_proximity_curve_2, 2, "R$$"),
            (&dev.residential_proximity_curve_3, 3, "R$$$"),
        ] {
            if c.borrow().is_none() {
                query_debug_output(&format!("|   + {name} proximity effect (disabled)\n"));
                continue;
            }
            let g = res()
                .get_proximity_map(BuildingOccupant_WealthType(w))
                .expect("proximity (the original does not test)");
            let val = g.get_cell_value(x, z);
            let r = term(c, f32::from(val));
            query_debug_output(&format!("|   + {name} proximity effect, f({val}): {r}\n"));
            v = v.wrapping_add(r);
        }
        for (c, t, name) in [
            (&dev.commercial_proximity_curve_a, 0x3320u32, "Co$$"),
            (&dev.commercial_proximity_curve_b, 0x3330, "Co$$$"),
        ] {
            if c.borrow().is_none() {
                query_debug_output(&format!("|   + {name} proximity effect (disabled)\n"));
                continue;
            }
            let g = commercial_proximity_map_09a(t).expect("commercial proximity (the original does not test)");
            let val = g.get_cell_value(x, z);
            let r = term(c, f32::from(val));
            query_debug_output(&format!("|   + {name} proximity effect, f({val}): {r}\n"));
            v = v.wrapping_add(r);
        }
        let aura = || ctx().aura_sim();
        if dev.park_curve.borrow().is_none() {
            query_debug_output("|   + park effect (disabled)\n");
        } else {
            let val = i32::from(
                aura().get_park_map().expect("aura slot 14 (the original does not test)").get_cell_value(x, z),
            );
            let r = term(&dev.park_curve, val.to_f32_lossy());
            query_debug_output(&format!("|   + park effect, f({val}): {r}\n"));
            v = v.wrapping_add(r);
        }
        for (i, name) in POLLUTION_NAMES.iter().enumerate() {
            let curves = dev.pollution_curves.borrow();
            let Some(c) = curves[i].as_ref() else {
                query_debug_output(&format!("|   + {name} pollution effect (disabled)\n"));
                continue;
            };
            let g = ctx()
                .pollution_sim()
                .get_pollution_grid(PollutionSimulator_PollutionType(i.trunc::<u32>()))
                .expect("pollution grid (the original does not test it)");
            let val = g.get_cell_value(x, z).cast_unsigned();
            let r = cvtt_i32_07b(curve_output_07b(c, f32::from(val)));
            query_debug_output(&format!("|   + {name} pollution effect, f({val}): {r}\n"));
            v = v.wrapping_add(r);
        }
        for (c, school) in [(&dev.school_grade_curve, true), (&dev.hospital_grade_curve, false)] {
            let name = if school { "school" } else { "hospital" };
            if c.borrow().is_none() {
                query_debug_output(&format!("|   + {name} effect (disabled)\n"));
                continue;
            }
            let g = if school { res().get_school_average_grade_map() } else { res().get_hospital_average_grade_map() };
            let val = g.expect("residential slot 39/40 (the original does not test)").get_cell_value(x, z);
            let r = term(c, val);
            query_debug_output(&format!("|   + {name} effect, f({}): {r}\n", cfmt_f_07b(f64::from(val), 1)));
            v = v.wrapping_add(r);
        }
        if dev.crime_curve.borrow().is_none() {
            query_debug_output("|   + crime effect (disabled)\n");
        } else {
            let g = ctx().crime_sim().get_crime_grid();
            let val = g.expect("crime grid (the original does not test)").get_cell_value(x, z);
            let r = term(&dev.crime_curve, f32::from(val));
            query_debug_output(&format!("|   + crime effect, f({val}): {r}\n"));
            v = v.wrapping_add(r);
        }
        let ts = || ctx().traffic_sim();
        if dev.commercial_traffic_curve.borrow().is_none() {
            query_debug_output("|   + traffic effect (disabled)\n");
        } else {
            let val = ts()
                .get_commercial_traffic_map()
                .expect("traffic slot 9 (the original does not test)")
                .get_cell_value(x, z);
            let r = term(&dev.commercial_traffic_curve, f32::from(val));
            query_debug_output(&format!("|   + traffic effect, f({val}): {r}\n"));
            v = v.wrapping_add(r);
        }
        if dev.trip_length_curve.borrow().is_none() {
            query_debug_output("|   + trip length effect (disabled)\n");
        } else {
            let raw =
                ts().get_trip_length_map().expect("traffic slot 13 (the original does not test)").get_cell_value(x, z);
            let val: u8 = if raw < 1 { 0xff } else { raw };
            let r = term(&dev.trip_length_curve, f32::from(val));
            query_debug_output(&format!("|   + trip length effect, f({val}): {r}\n"));
            v = v.wrapping_add(r);
        }
        if dev.landmark_curve.borrow().is_none() {
            query_debug_output("|   + landmark effect (disabled)\n");
        } else {
            let val = i32::from(
                aura().get_landmark_map().expect("aura slot 15 (the original does not test)").get_cell_value(x, z),
            );
            let r = term(&dev.landmark_curve, val.to_f32_lossy());
            query_debug_output(&format!("|   + landmark effect, f({val}): {r}\n"));
            v = v.wrapping_add(r);
        }
        if dev.transient_aura_curve.borrow().is_none() {
            query_debug_output("|   + Transient effect (disabled)\n");
        } else {
            let val = aura()
                .get_transient_aura_grid()
                .expect("aura slot 13 (the original does not test)")
                .get_cell_value(x, z)
                .cast_unsigned();
            let r = term(&dev.transient_aura_curve, f32::from(val));
            query_debug_output(&format!("|   + transient effect, f({val}): {r}\n"));
            v = v.wrapping_add(r);
        }
        query_debug_output(&format!("|   = {v}\n"));
        let cap =
            dev.capacity_map.borrow().clone().expect("+0x208 (the original does not test)").get_tract_value(tx, tz);
        let bdsc = ::av_sim::building_development_simulator::BuildingDevelopmentSimulator::concrete(&bds)
            .expect("cSC4BuildingDevelopmentSimulator concrete");
        let mut day = 0u32;
        for i in 1..=8u8 {
            let key = ::av_sim::building_development_simulator::GrowthKey(BuildingDevelopmentSimulator_GrowthProfile {
                developer: Some(dev_rc.clone()),
                value_8: tx,
                density_type: tz,
                min_level: i,
            });
            if let Some(d) = bdsc.growth_profiles.borrow().get(&key) {
                day = *d;
            }
        }
        if day != 0 {
            let today = ctx().simulator().get_sim_date().expect("GetSimDate (the original does not test)").day_number();
            let lock = bdsc.plan_count_198.get();
            if today.wrapping_sub(day) < lock {
                let ds = date_string_09a(day, 0);
                query_debug_output("|   \n");
                query_debug_output(&format!("|   Growth was locked down on {} for {lock} days\n", ds.as_str()));
            }
        }
        query_debug_output("|   \n");
        query_debug_output(&format!("| As calculated last cycle for tract ({tx}, {tz})\n"));
        let pop =
            dev.population_map.borrow().clone().expect("+0x200 (the original does not test)").get_tract_value(tx, tz);
        query_debug_output(&format!("|   Population:        {pop}\n"));
        query_debug_output(&format!("|   Existing capacity: {cap}\n"));
        let maxc =
            dev.max_capacity_map.borrow().clone().expect("+0x210 (the original does not test)").get_tract_value(tx, tz);
        query_debug_output(&format!("|   Maximum capacity:  {maxc}\n"));
        let des = dmap.get_tract_value(tx, tz);
        query_debug_output(&format!("|   Desirability:      {des}\n"));
    }
}

/// Parameter ID of the performance meter value.
pub const PARAM_PERFORMANCE_VALUE: u32 = 0xea56_3ab0;
/// Message type handled by QueryMessageFilter (`cmpl $0x16`).
pub const MSG_QUERY_FILTER_PAINT: u32 = 22;
/// IID asked of `EnumChildren` by the query dialogs (582615329).
pub const IID_QUERY_ENUM: u32 = 582_615_329;
/// Script instance of the query dialog, identified by the group id below (type 0 in the dialog resource table).
pub const QUERY_DIALOG_GROUP: u32 = 0x96a0_06b0;
/// Occupant property with the dialog's script instance (709468037).
pub const PROP_QUERY_DIALOG_INSTANCE: u32 = 709_468_037;
/// Child of the dialog that gets the QueryDialogWinProc (the interface lookup 1401345302 on the dialog).
pub const IID_QUERY_DIALOG_GEN: u32 = 1_401_345_302;

impl av_win::win::WinMessageFilter for QueryMessageFilter {
    /// Handles only message 22. If the window has the performance parameter and a bitmap interface, draws the meter with that float and returns true; otherwise returns false.
    /// Reads the value with `get_f32`, since the meter only ever stores a float.
    fn do_message(&self, win: Option<&av_win::win::WinRef>, msg: &mut av_win::message::Message) -> bool {
        if msg.msg_type != MSG_QUERY_FILTER_PAINT {
            return false;
        }
        let win = win.expect("cIGZWin* (the original does not test)");
        let Some(param) = win.get_param(PARAM_PERFORMANCE_VALUE) else { return false };
        let Some(bmp) = av_win::controls::bmp::as_bmp(&**win) else { return false };
        let v = param.borrow().get_f32().unwrap_or(0.0);
        ViewInputControlQuery::draw_performance_meter(&*bmp, v);
        true
    }
}

/// An enumeration callback: (window, id, window ref, context occupant) -> keep going.
type EnumSetFn = fn(Option<&dyn WinInterface>, u32, &av_win::win::WinRef, Option<&Rc<dyn OccupantInterface>>) -> bool;

thread_local! {
    /// Enumeration callback, swapped to the value-update function while the query dialog is modal.
    pub static ENUM_SET_FUNCTION: Cell<Option<EnumSetFn>> = const { Cell::new(None) };
    /// Context occupant for the enumeration callbacks, held with a reference.
    pub static ENUM_CONTEXT1: RefCell<Option<Rc<dyn OccupantInterface>>> = const { RefCell::new(None) };
    /// Second enumeration context, passed by the message tick to the set function, which reads it as an occupant like the first context. Every writer stores null.
    pub static ENUM_CONTEXT2: RefCell<Option<Rc<dyn OccupantInterface>>> = const { RefCell::new(None) };
    /// The currently open query dialog window, if any.
    pub static WIN_QUERY_DIALOG: RefCell<Option<av_win::win::WinRef>> = const { RefCell::new(None) };
}

/// What a query card is about: what the query dialog it stands for would show.
#[derive(Clone)]
pub enum QueryCardSubject {
    /// A building or another occupant with a query dialog of its own.
    Occupant(Rc<dyn OccupantInterface>),
    /// The cells of a zone dialog (airport, seaport, landfill) or of a neighbour connection dialog; each cell fills
    /// its own controls of the layout.
    Cells(Vec<CellInfo>),
}

/// A query shown by the HTML HUD as a card instead of the query dialog: with the HUD on, the query tool opens no
/// dialog window. The card keeps what the dialog would be built from, so the HUD fills it from the same layout and
/// the same value functions.
#[derive(Clone)]
pub struct QueryCard {
    /// The dialog's UI script instance (group [`QUERY_DIALOG_GROUP`]): the layout of the card's rows.
    pub layout: u32,
    /// What the card is about.
    pub subject: QueryCardSubject,
    /// How many times the game refreshed the dialog's values (every ten game days) since the card opened.
    pub revision: u32,
}

/// The open query card and what it changed in the view while it is up.
struct OpenQueryCard {
    card: QueryCard,
    /// The coverage categories the view's helper had before the card showed the occupant's coverage, and the timer
    /// that draws the coverage ring while the card is up.
    coverage: Option<(u32, av_win::rz::CallbackTimer)>,
}

thread_local! {
    static QUERY_CARD: RefCell<Option<OpenQueryCard>> = const { RefCell::new(None) };
}

impl ViewInputControlQuery {
    /// The open query card, if any.
    pub fn query_card() -> Option<QueryCard> {
        QUERY_CARD.with_borrow(|c| c.as_ref().map(|c| c.card.clone()))
    }

    /// Opens a card for an occupant's query dialog `layout`: the view shows the occupant's coverage as the dialog
    /// does while it is up. An open card ends first.
    fn open_occupant_card(layout: u32, occ: &Rc<dyn OccupantInterface>) -> bool {
        Self::end_query_card();
        let view = ctx().view3d();
        let helper = view.get_coverage_helper().expect("GetCoverageHelper (the original does not test)");
        let old_categories = helper.categories.get();
        let categories = coverage_categories_for_occupant(&helper, occ);
        let coverage = (categories != 0).then(|| {
            helper.set_categories(categories);
            helper.recalc_coverage();
            let timer = av_win::rz::CallbackTimer::new();
            timer.set_callback_function(Some(Box::new(Self::coverage_ring_callback)));
            timer.start_periodic(330, None);
            (old_categories, timer)
        });
        let card = QueryCard { layout, subject: QueryCardSubject::Occupant(occ.clone()), revision: 0 };
        QUERY_CARD.set(Some(OpenQueryCard { card, coverage }));
        true
    }

    /// Opens a card for the cell dialog `layout`. An open card ends first.
    fn open_cell_card(layout: u32, cells: &[CellInfo]) -> bool {
        Self::end_query_card();
        let card = QueryCard { layout, subject: QueryCardSubject::Cells(cells.to_vec()), revision: 0 };
        QUERY_CARD.set(Some(OpenQueryCard { card, coverage: None }));
        true
    }

    /// Ends the open query card, as closing its dialog does: the view's coverage categories come back and the
    /// coverage ring stops. Nothing the card shows was edited, so nothing is applied. False without a card.
    pub fn end_query_card() -> bool {
        let Some(open) = QUERY_CARD.take() else { return false };
        if let Some((categories, timer)) = open.coverage {
            timer.stop();
            if let Some(helper) = ctx().try_view3d().and_then(|v| v.get_coverage_helper()) {
                helper.set_categories(categories);
                helper.recalc_coverage();
            }
        }
        true
    }
}

/// Property ID that marks health coverage (category bit 4). Education uses 0x691b42b3 (bit 8).
pub const COVERAGE_PROP_HEALTH: u32 = 0x091b_42a2;
pub const COVERAGE_PROP_EDUCATION: u32 = 0x691b_42b3;

/// Returns coverage category bits for an occupant: police station (bit 1) and fire station (bit 2) from the simulators, plus health (bit 4) and education (bit 8) from properties.
/// Lives here, beside its only caller; the helper type itself is in av_iface.
fn coverage_categories_for_occupant(_h: &CoverageRadiusEffectHelper, o: &Rc<dyn OccupantInterface>) -> u32 {
    let fire = ctx().fire_protection_sim();
    let police = ctx().police_sim();
    let h = o.as_property_holder();
    let police_bits = u32::from(police.is_police_station(Some(o)));
    let fire_bits = if fire.is_fire_station(Some(o)) { police_bits + 2 } else { police_bits };
    let h = h.expect("AsPropertyHolder (the original does not test)");
    let mut l52 = 0u32;
    let with_health =
        if ::av_lib::property::PropertyHelp::get_property_value_uint32(&*h, COVERAGE_PROP_HEALTH, &mut l52) {
            fire_bits | 4
        } else {
            fire_bits
        };
    if ::av_lib::property::PropertyHelp::get_property_value_uint32(&*h, COVERAGE_PROP_EDUCATION, &mut l52) {
        with_health | 8
    } else {
        with_health
    }
}
/// Creates a window from the script resource with the given id and no parent, as the query dialog does.
fn create_window_from_script_no_parent(key: &av_iface::iface::ResourceKey, id: u32) -> Option<av_win::win::WinRef> {
    crate::app_statics::create_window_from_script_opt(key, None, id)
}

/// The static functions of cSC4ViewInputControlQuery the lower crates call, as the app stores them
/// in the static-class slot (`ctx().view_input_control_query_statics()`).
pub struct QueryStatics;

impl av_iface::app::ViewInputControlQueryStatics for QueryStatics {
    /// The first step reads the occupant's properties, so a null occupant is not handled.
    fn do_query_dialog(&self, occupant: Option<&Rc<dyn OccupantInterface>>) -> bool {
        ViewInputControlQuery::do_query_dialog(
            occupant.expect("DoQueryDialog(NULL): the original reads the occupant's properties"),
        )
    }
}

impl ViewInputControlQuery {
    /// Shows the query dialog for the given occupant and returns whether the user accepted it (modal result 0).
    /// The occupant's property 709468037 holds the dialog script instance, identified by the script group id. The dialog is a top-level window with no parent.
    /// The view switches to the occupant's coverage categories and recalculates them. A 330 ms timer calls the coverage ring callback while the dialog is open.
    /// The dialog is centered. Its child window gets the query dialog window procedure bound to the occupant, and the child controls get the query message filter and the set-value enumerator.
    /// While the modal loop runs, the enumerator switches to the update-value function. The window's location is saved before the modal loop and restored after it.
    /// If the modal result is 0, the get-value enumerator reads the values back.
    /// Afterwards the filter is cleared, the window procedure drops its occupant, the dialog is destroyed, focus returns to the view, the previous categories are restored, and the timer is stopped.
    /// Returns true when the modal result is 0.
    pub fn do_query_dialog(occ: &Rc<dyn OccupantInterface>) -> bool {
        let h = occ.as_property_holder();
        let Some(inst) = prop_u32_07b_opt(h.as_ref(), PROP_QUERY_DIALOG_INSTANCE) else {
            return false;
        };
        if crate::view3_d_win::classic_panels_replaced() {
            return Self::open_occupant_card(inst, occ);
        }
        let key = av_iface::iface::ResourceKey { type_id: 0, group_id: QUERY_DIALOG_GROUP, instance_id: inst };
        let Some(dlg) = create_window_from_script_no_parent(&key, 0x1000_0005) else { return false };
        let view = ctx().view3d();
        let helper = view.get_coverage_helper().expect("GetCoverageHelper (the original does not test)");
        let old_categories = helper.categories.get();
        let cats = coverage_categories_for_occupant(&helper, occ);
        let timer = av_win::rz::CallbackTimer::new();
        if cats != 0 {
            helper.set_categories(cats);
            view.get_coverage_helper().expect("GetCoverageHelper").recalc_coverage();
            timer.set_callback_function(Some(Box::new(Self::coverage_ring_callback)));
            timer.start_periodic(330, None);
        }
        dlg.pull_to_front();
        let proc_ = if dlg.query_interface(IID_QUERY_DIALOG_GEN) {
            let p = Rc::new(QueryDialogWinProc::new(dlg.clone()));
            p.add_ref();
            p.set_occupant(Some(occ));
            av_win::controls::set_win_proc(&dlg, Some(p.clone() as Rc<dyn av_win::win::WinProcInterface>));
            Some(p)
        } else {
            None
        };
        let filter: Rc<dyn av_win::win::WinMessageFilter> = Rc::new(QueryMessageFilter);
        dlg.enum_children(IID_QUERY_ENUM, &mut |_, _, c| Self::enum_func_set_filter(c, &filter));
        ENUM_SET_FUNCTION.with(|f| f.set(Some(Self::enum_func_update_value)));
        ENUM_CONTEXT1.with(|c| *c.borrow_mut() = Some(occ.clone()));
        ENUM_CONTEXT2.with(|c| *c.borrow_mut() = None);
        WIN_QUERY_DIALOG.with(|w| *w.borrow_mut() = Some(dlg.clone()));
        dlg.enum_children(IID_QUERY_ENUM, &mut |p, id, c| Self::enum_func_set_value(Some(p), id, c, Some(occ)));
        let wm = av_win::services::wm().expect("RZ::WM (the original does not test)");
        let saver = ctx().win_location_saver();
        saver.restore_window_location(Some(&dlg), true);
        let r = wm.do_modal_win(&dlg);
        saver.save_window_location(Some(&dlg));
        ENUM_SET_FUNCTION.with(|f| f.set(None));
        ENUM_CONTEXT1.with(|c| c.borrow_mut().take());
        ENUM_CONTEXT2.with(|c| *c.borrow_mut() = None);
        WIN_QUERY_DIALOG.with(|w| w.borrow_mut().take());
        if r == 0 {
            dlg.enum_children(IID_QUERY_ENUM, &mut |p, id, c| Self::enum_func_get_value(Some(p), id, c, Some(occ)));
        }
        dlg.enum_children(IID_QUERY_ENUM, &mut |_, _, c| Self::enum_func_clear_filter(c, &filter));
        if let Some(p) = &proc_ {
            p.set_occupant(None);
        }
        wm.destroy_window(&dlg);
        let vw = view.as_igz_win().expect("AsIGZWin (the original does not test)");
        wm.set_focus(Some(&vw));
        if cats != 0 {
            helper.set_categories(old_categories);
            view.get_coverage_helper().expect("GetCoverageHelper").recalc_coverage();
            timer.stop();
        }
        r == 0
    }

    /// Sums trips per trip type (9 counters) from the lots in the rectangle and from the neighbor connections, counting only trips with flags (`& 0xa`) == 8.
    /// A source counts all its trips if one of its source cells crosses the rectangle; otherwise only trips whose route crosses a cell in it.
    /// Travel-type bits 0..8 of the route give the types (bit 0 is dropped if the route is masked with 0x1cc).
    /// Writes '%s: %d' for each non-zero type, separated by newlines. If nothing was written, writes LTEXT 0x2baab5c0.
    /// The lot iterator is not released here; see [`walk_safe_lots`].
    pub fn calculate_trip_volume_from_traffic_paths_rect(&self, rect: &GridRect<i32>, s: &mut EngineString, alt: bool) {
        let mut counts = [0i32; 9];
        let mut count_source = |this: &Self, ts: &Rc<dyn TrafficSource>| {
            let list = ts.get_trip_data_list();
            let _ = ts.get_source_cells();
            let inter = source_cells_intersect_21a(&ts.get_source_cells(), rect);
            let trips: Vec<Rc<TripData>> = list.borrow().clone();
            for t in &trips {
                if t.byte_36 & 0xa != 8 {
                    continue;
                }
                if !inter && !this.does_route_cross_cell(t, rect, alt) {
                    continue;
                }
                let v = Self::get_route_travel_types(t, alt);
                let v = if (v.trunc::<u16>() & 0x1cc) == 0 { v } else { v & 0xffff_fffe };
                for (bit, c) in counts.iter_mut().enumerate() {
                    if (v >> bit) & 1 != 0 {
                        *c = c.wrapping_add(t.value_30.cast_signed());
                    }
                }
            }
        };
        let lm = ctx().lot_manager();
        walk_safe_lots(&*lm, |lot| {
            if let Some(ts) = lot.as_traffic_source() {
                count_source(self, &ts);
            }
        });
        let mut conns = Vec::new();
        ctx().neighbors_sim().get_all_connections(&mut conns);
        for c in &conns {
            if let Some(ts) = c.as_traffic_source() {
                count_source(self, &ts);
            }
        }
        for (i, &n) in counts.iter().enumerate() {
            if n != 0 {
                if !s.as_str().is_empty() {
                    s.append("\n");
                }
                let name = crate::app_statics::sl_string_load(QUERY_TEXT_GROUP, TRAVEL_TYPE_STRINGS[i], true)
                    .unwrap_or_default();
                s.append(&format!("{name}: {n}"));
            }
        }
        if s.as_str().is_empty() {
            set_text(
                s,
                &crate::app_statics::sl_string_load(QUERY_TEXT_GROUP, TRIP_VOLUME_NONE, true).unwrap_or_default(),
            );
        }
    }
}

/// `cSCPropertyHelp::GetPropertyValue(cISCPropertyHolder` const*, unsigned int, unsigned int&)
/// with a possibly null holder (the original passes the `AsPropertyHolder` directly).
fn prop_u32_07b_opt(h: Option<&Rc<dyn PropertyHolderInterface>>, id: u32) -> Option<u32> {
    let mut out = 0u32;
    (prop_u32_07b(&**h?, id, &mut out)).then_some(out)
}

/// Bool property that makes the hover go up from the occupant to the lot's building (1788208387 = 0x6a95e503).
pub const PROP_QUERY_LOT_BUILDING: u32 = 0x6a95_e503;
/// Occupant group accepted during unfiltered hover (group 4102).
pub const OCCUPANT_GROUP_QUERY_HOVER: u32 = 4102;

impl ViewInputControlQuery {
    /// The three floats (the last terrain position under the mouse).
    fn last_pos(&self) -> [f32; 3] {
        [
            f32::from_bits(self.last_pos_x_bits().cast_unsigned()),
            f32::from_bits(self.last_pos_y_bits().cast_unsigned()),
            f32::from_bits(self.last_pos_z_bits().cast_unsigned()),
        ]
    }

    fn set_last_pos(&self, p: [f32; 3]) {
        self.put_last_pos_x_bits(p[0].to_bits().cast_signed());
        self.put_last_pos_y_bits(p[1].to_bits().cast_signed());
        self.put_last_pos_z_bits(p[2].to_bits().cast_signed());
    }

    /// Clears the hover flag. Without a view, returns true.
    /// Uses the queriable-occupant filter for type 1 and the hover filter otherwise. The occupant is found by picking; if one is found, the flag is set and, if it has property 0x6a95e503, the building of its lot is used instead.
    /// Without an occupant, picks terrain. If the terrain's lot building is accepted by the filter (type 1, flag set) or is of group 4102 (other types, which always set the flag), it becomes the occupant.
    /// If the position changed by at least 0.0001 on either axis, stores the new position; the clear flag is set when there is no occupant.
    /// With an occupant and terrain querying enabled, only the terrain pick updates the stored position.
    /// A new occupant: the old one loses its highlight and the new one is stored. Without a new occupant, the highlight is cleared; otherwise the highlight is set to 7 and the highlight state to 7, and the tip text is cleared and the tip hidden.
    /// If the second state flag is clear, starts a one-shot timer of the delay in the hover delay field (in ms) and sets the timer flag.
    /// If the tip is visible, its point of interest is set to (x, y). Returns true.
    pub fn on_mouse_move(self: &Rc<Self>, x: i32, y: i32, _flags: u32) -> bool {
        self.put_hover_found(0);
        let Some(view) = self.base.view3d.borrow().clone() else { return true };
        let type1 = self.query_type() == 1;
        let filter: Rc<dyn OccupantFilterInterface> = if type1 {
            QueriableOccupantFilter::default().into_rc()
        } else {
            HoverQueriableOccupantFilter::default().into_rc()
        };
        let mut occ = pick_queriable_occupant(x, y, Some(&filter));
        if let Some(o) = occ.clone() {
            self.put_hover_found(1);
            let b = property_bool_07a(o.as_property_holder().as_ref(), PROP_QUERY_LOT_BUILDING).unwrap_or(false);
            if b {
                let lm = ctx().lot_manager();
                if let Some(lot) = lm.get_occupant_lot(Some(&o))
                    && let Some(bo) = lot.get_building()
                {
                    occ = Some(bo.as_occupant());
                }
            }
        }
        let clear;
        if self.hover_found() == 0 {
            let mut pos = [0f32; 3];
            if view.pick_terrain(x, y, &mut pos, false) {
                let (mut cx, mut cz) = (0, 0);
                ctx().city().position_to_cell(pos[0], pos[2], &mut cx, &mut cz);
                let lm = ctx().lot_manager();
                if let Some(lot) = lm.get_lot(cx, cz, false) {
                    let bo = lot.get_building();
                    if let Some(bo) = bo {
                        let bocc = bo.as_occupant();
                        if type1 {
                            if filter.is_occupant_included(Some(&bocc)) {
                                occ = Some(bo.as_occupant());
                                self.put_hover_found(1);
                            }
                        } else if bocc.is_occupant_group(OCCUPANT_GROUP_QUERY_HOVER) {
                            occ = Some(bo.as_occupant());
                        }
                    }
                }
                if !type1 {
                    self.put_hover_found(1);
                }
            }
            let last = self.last_pos();
            let same = (last[0] - pos[0]).abs() < 0.0001f32
                && (last[1] - pos[1]).abs() < 0.0001f32
                && (last[2] - pos[2]).abs() < 0.0001f32;
            if same {
                clear = false;
            } else {
                self.set_last_pos(pos);
                clear = occ.is_none();
            }
        } else {
            if self.terrain_query_enabled.get() != 0 {
                let mut p = self.last_pos();
                view.pick_terrain(x, y, &mut p, false);
                self.set_last_pos(p);
            }
            clear = false;
        }
        let cur = self.occupant.borrow().clone();
        let changed = match (&occ, &cur) {
            (Some(a), Some(b)) => !Rc::ptr_eq(a, b),
            (None, None) => false,
            _ => true,
        };
        let mut do_clear = clear;
        if changed {
            if let Some(old) = cur {
                old.set_highlight(self.saved_highlight.get(), false);
                self.set_highlight_state(0);
            }
            *self.occupant.borrow_mut() = occ.clone();
            match &occ {
                None => {
                    self.saved_highlight.set(0);
                    view.clear_cursor_text(QUERY_CURSOR_TEXT);
                    let cw = self.tip.borrow().clone().expect("+0x68 (the original does not test)");
                    cw.as_igz_win().expect("AsIGZWin").hide_window();
                    do_clear = false;
                }
                Some(o) => {
                    self.saved_highlight.set(o.get_highlight());
                    o.set_highlight(7, false);
                    self.set_highlight_state(7);
                    do_clear = true;
                }
            }
        }
        if do_clear {
            view.clear_cursor_text(QUERY_CURSOR_TEXT);
            let cw = self.tip.borrow().clone().expect("+0x68 (the original does not test)");
            cw.as_igz_win().expect("AsIGZWin").hide_window();
        }
        if self.mouse_down.get() == 0 {
            self.timer.stop();
            self.put_tip_enabled(1);
            self.timer.start_one_shot(self.tip_delay_ms(), Some(av_win::rz::KeepAlive::Object(self.clone())));
        }
        let Some(c) = self.tip.borrow().clone() else { return true };
        if c.as_igz_win().expect("AsIGZWin").is_visible() {
            c.set_point_of_interest(&IntPoint { x, y });
        }
        true
    }

    /// Stops the hover timer, clears the cursor text (0x2a456cb1) and hides the tip.
    /// If an occupant is held: unhighlights it, clears the highlight state and releases it. Clears the hover flag and returns true.
    pub fn on_mouse_exit(&self) -> bool {
        self.timer.stop();
        self.view3d().clear_cursor_text(QUERY_CURSOR_TEXT);
        let cw = self.tip.borrow().clone().expect("+0x68 (the original does not test)");
        cw.as_igz_win().expect("AsIGZWin").hide_window();
        let occ = self.occupant.borrow().clone();
        if let Some(o) = occ {
            o.set_highlight(self.saved_highlight.get(), false);
            self.set_highlight_state(0);
            self.occupant.borrow_mut().take();
        }
        self.put_hover_found(0);
        true
    }
}

/// sSimoleonSymbol of `SetStaticControlSimoleonsFloat` (guarded local static, bytes 0xc2 0xa7: "§" in UTF-8).
pub const SIMOLEON_SYMBOL: &str = "\u{a7}";
/// Format that `SetStaticControlSimoleonsFloat` passes to the language object ("%.2f", 0x66322e25).
pub const SIMOLEONS_FLOAT_FORMAT: &str = "%.2f";
/// IID of BuildingOccupantInterface asked by `SetOrGetName` for `SetName` (-2015517783).
pub const IID_BUILDING_OCCUPANT_09B: u32 = 0x87dd_a3a9;
/// Lot state value for an abandoned lot.
pub const LOT_STATE_ABANDONED: u32 = 4;
/// Text IDs (group 0xea5524eb) for abandonment reasons 1, 2, 3, 4 and 6.
pub const ABANDON_REASON_TEXTS: [(u32, u32); 5] =
    [(1, 0xcc06_a5de), (2, 0xcc06_a5df), (3, 0xcc06_a5e0), (4, 0xcc06_a5e1), (6, 0xcc06_a5e2)];
/// Fraction (0.8) above which usage meters are treated as high; the matching low fraction is 0.2.
pub const USAGE_HIGH_FRACTION: f32 = 0.8;
pub const USAGE_RANGE: f32 = f32::from_bits(0x3e4c_cccc);

// The money string via the language utility is not yet wired to avenue (same todo! as in view3_d_win.rs).
// Formats through the av_win language utility (`value_support::language_utility`), as `network_tool_ui.rs` in av_networks does.
fn language_make_money_string_09b(v: i64) -> EngineString {
    struct Lu(Rc<dyn av_win::controls::value_support::LanguageUtility>);
    impl ::av_lib::utility::LanguageUtilityMoney for Lu {
        fn make_money_string(&self, v: i64, out: &mut EngineString, sym: Option<&EngineString>) -> bool {
            let mut s = String::new();
            let r = self.0.make_money_string(v, &mut s, sym.map(av_api::EngineString::to_char));
            *out = EngineString::from_str(&s);
            r
        }
    }
    let lu = Lu(av_win::controls::value_support::language_utility().expect("RZ::LM()->GetLanguageUtility(0)"));
    let svc = ::av_lib::utility::UtilityServices { language_utility: Some(&lu), ..Default::default() };
    let mut out = EngineString::new();
    ::av_lib::utility::format_money_string(v, &mut out, &svc);
    out
}
/// Formats the value with the given format through Sprintf; the language utility is not consulted.
fn language_format_number_09b(fmt: &str, v: f64) -> EngineString {
    let _lu = av_win::controls::value_support::language_utility().expect("RZ::LM()->GetLanguageUtility(0)");
    let mut out = EngineString::new();
    framework::language::make_formatted_number_string(v, &mut out, &EngineString::from_str(fmt));
    out
}

/// Usage meter for airports, ports, landfills and jails. Returns 0 without capacity. Above 80% usage, the value is `(cap - usage) / (cap * 0.2)`, or 0 if usage exceeds capacity (unsigned). Otherwise 1.0.
/// The u32 inputs are converted to float before the division.
pub fn usage_meter_value(used: u32, cap: u32) -> f32 {
    if cap == 0 {
        return 0.0;
    }
    let capf = u64::from(cap).to_f32_lossy();
    let usedf = u64::from(used).to_f32_lossy();
    if usedf > USAGE_HIGH_FRACTION * capf {
        let d = if cap > used { u64::from(cap - used).to_f32_lossy() } else { 0.0 };
        d / (capf * USAGE_RANGE)
    } else {
        1.0
    }
}

/// Jail meter: 0 without capacity; otherwise the usage `(u32)(i64)(percentage * cap)`, clamped.
pub fn jail_meter_value(pct: f32, cap: u32) -> f32 {
    if cap == 0 {
        return 0.0;
    }
    let used = cvtt_i64_09b(pct * u64::from(cap).to_f32_lossy()).trunc::<u32>();
    usage_meter_value(used, cap)
}

/// Incinerator meter: `(float)(u32)(i64)(efficiency * 100.0)`.
pub fn incinerator_meter_value(e: f32) -> f32 {
    u64::from(cvtt_i64_09b(e * 100.0f32).trunc::<u32>()).to_f32_lossy()
}

/// Recycling meter: if current is above the percentage-zero threshold, the value is current / maximum; otherwise 0. The result is then capped at 1.0, but NaN passes through unchanged.
pub fn recycling_meter_value(cur: f32, max: f32) -> f32 {
    let v = if cur > 0.0f32 { cur / max } else { 0.0 };
    if 1.0f32 < v { 1.0 } else { v }
}

/// Transit station meter: 0 with no data or a first field of 0; 1 if the second field is 0; otherwise first / second as floats, capped at 1.0.
pub fn transit_meter_value(ok: bool, f0: u32, fc: u32) -> f32 {
    if !ok || f0 == 0 {
        0.0
    } else if fc == 0 {
        1.0
    } else {
        let r = u64::from(f0).to_f32_lossy() / u64::from(fc).to_f32_lossy();
        if r > 1.0f32 { 1.0 } else { r }
    }
}

impl ViewInputControlQuery {
    /// Sets the static control text to the value formatted as an integer (`%d`).
    pub fn set_static_control_numeric(win: Option<&dyn WinInterface>, id: u32, v: u32) -> bool {
        Self::set_static_control_text(win, id, &format!("{}", v.cast_signed()))
    }

    /// Sets the static control text to the value formatted as a percentage (`%d%%`).
    pub fn set_static_control_numeric_percent(win: Option<&dyn WinInterface>, id: u32, v: u32) -> bool {
        Self::set_static_control_text(win, id, &format!("{}%", v.cast_signed()))
    }

    /// Sets the static control text to the simoleon amount formatted with the money-string routine.
    pub fn set_static_control_simoleons(win: Option<&dyn WinInterface>, id: u32, v: i64) -> bool {
        let s = language_make_money_string_09b(v);
        Self::set_static_control_text(win, id, s.as_str())
    }

    /// Formats the value with the language utility as `%.2f` and puts the § symbol in front of it.
    pub fn set_static_control_simoleons_float(win: Option<&dyn WinInterface>, id: u32, v: f64) -> bool {
        let n = language_format_number_09b(SIMOLEONS_FLOAT_FORMAT, v);
        let t = format!("{SIMOLEON_SYMBOL}{}", n.as_str());
        Self::set_static_control_text(win, id, &t)
    }

    /// Set: shows the occupant's current name in the edit control. Get: reads the edit text. If it was read and differs from the current name (by size or bytes), and the occupant is a building occupant, the new name is applied to it.
    /// Returns the result of the edit-control call.
    pub fn set_or_get_name(
        win: &dyn WinInterface,
        id: u32,
        set: bool,
        occ: Option<&Rc<dyn OccupantInterface>>,
    ) -> bool {
        let mut name = EngineString::new();
        Self::get_occupant_name(occ, &mut name);
        if set {
            return Self::set_edit_control_text(Some(win), id, name.as_str());
        }
        let Some((mut text, _len)) = Self::edit_control_text(Some(win), id) else { return false };
        if name.as_str().as_bytes() != text.as_str().as_bytes() {
            let occ = occ.expect("cISC4Occupant* (the original does not test)");
            if let Some(b) = occ.as_building_occupant() {
                b.set_name(&mut text);
            }
        }
        true
    }

    /// Only acts on set; get returns false. If the occupant's lot is abandoned (state 4), shows the reason text for vacate reasons 1, 2, 3, 4 and 6; other reasons give empty text.
    /// The window is shown only when there is text, receives the text, and the function returns true.
    pub fn set_or_get_why_occupant_abandoned(
        win: &dyn WinInterface,
        id: u32,
        set: bool,
        occ: Option<&Rc<dyn OccupantInterface>>,
    ) -> bool {
        if !set {
            return false;
        }
        let mut text = String::new();
        let lm = ctx().lot_manager();
        if let Some(lot) = lm.get_occupant_lot(occ)
            && lot.get_state().0 == LOT_STATE_ABANDONED
        {
            let r = lot.get_vacate_reason().0.cast_unsigned();
            if let Some(&(_, t)) = ABANDON_REASON_TEXTS.iter().find(|(k, _)| *k == r) {
                text = crate::app_statics::sl_string_load(QUERY_TEXT_GROUP, t, true).unwrap_or_default();
            }
        }
        av_win::controls::utils::set_window_visible(win, id, !text.is_empty(), false);
        Self::set_static_control_text(Some(win), id, &text);
        true
    }

    /// Get: returns true. Set: the meter shows the station efficiency of the fire-protection simulator (slot 10).
    pub fn set_or_get_fire_station_effectiveness(
        win: &dyn WinInterface,
        id: u32,
        set: bool,
        occ: Option<&Rc<dyn OccupantInterface>>,
    ) -> bool {
        if !set {
            return true;
        }
        let v = ctx().fire_protection_sim().get_station_efficiency(occ);
        Self::set_performance_meter_value(Some(win), id, v)
    }

    /// Get: returns true. Set: the meter shows the station efficiency of the police simulator (slot 25).
    pub fn set_or_get_police_station_effectiveness(
        win: &dyn WinInterface,
        id: u32,
        set: bool,
        occ: Option<&Rc<dyn OccupantInterface>>,
    ) -> bool {
        if !set {
            return true;
        }
        let v = ctx().police_sim().get_station_efficiency(occ);
        Self::set_performance_meter_value(Some(win), id, v)
    }

    /// Get: returns true. Occupancy is `(u32)(i64)(jailed percentage * capacity)`, where the percentage comes from slot 36 and the capacity from slot 35; shown on the usage meter.
    pub fn set_or_get_jail_condition(
        win: &dyn WinInterface,
        id: u32,
        set: bool,
        occ: Option<&Rc<dyn OccupantInterface>>,
    ) -> bool {
        if !set {
            return true;
        }
        let ps = ctx().police_sim();
        let pct = ps.get_jailed_percentage();
        let cap = ps.get_jail_capacity_for_occupant(occ).cast_unsigned();
        Self::set_performance_meter_value(Some(win), id, jail_meter_value(pct, cap))
    }

    /// Get: returns true. Uses the lot in the given cell; if found and the airport usage values (slot 12) are available, shows the usage meter. Otherwise 0.
    pub fn set_or_get_airport_air_traffic_volume(win: &dyn WinInterface, id: u32, set: bool, x: i32, z: i32) -> bool {
        if !set {
            return true;
        }
        let lot = ctx().lot_manager().get_lot(x, z, false);
        let mut v = 0.0;
        if let Some(lot) = lot {
            let dev = ctx().city().get_airport_developer();
            let dev = dev.expect("GetAirportDeveloper (the original does not test)");
            let (mut used, mut cap) = (0u32, 0u32);
            if dev.get_airport_usage_values(Some(&lot), &mut used, &mut cap) {
                v = usage_meter_value(used, cap);
            }
        }
        Self::set_performance_meter_value(Some(win), id, v)
    }

    /// Same as the airport meter, for the seaport: its developer and usage values.
    pub fn set_or_get_seaport_sea_traffic_volume(win: &dyn WinInterface, id: u32, set: bool, x: i32, z: i32) -> bool {
        if !set {
            return true;
        }
        let lot = ctx().lot_manager().get_lot(x, z, false);
        let mut v = 0.0;
        if let Some(lot) = lot {
            let dev = ctx().city().get_seaport_developer();
            let dev = dev.expect("GetSeaportDeveloper (the original does not test)");
            let (mut used, mut cap) = (0u32, 0u32);
            if dev.get_seaport_usage_values(Some(&lot), &mut used, &mut cap) {
                v = usage_meter_value(used, cap);
            }
        }
        Self::set_performance_meter_value(Some(win), id, v)
    }

    /// Get: returns true. If the school query data (resident simulator slot 26) is unavailable, returns false. Otherwise the meter uses the float at byte offset 68 of the query data.
    pub fn set_or_get_school_grade(
        win: &dyn WinInterface,
        id: u32,
        set: bool,
        occ: Option<&Rc<dyn OccupantInterface>>,
    ) -> bool {
        if !set {
            return true;
        }
        let mut q = empty_query_09b();
        if !ctx().residential_sim().get_school_query_data(occ, &mut q) {
            return false;
        }
        Self::set_performance_meter_value(Some(win), id, f32::from_bits(q.budget_value_44))
    }

    /// Same as the school grade, using the hospital query data (slot 27).
    pub fn set_or_get_hospital_grade(
        win: &dyn WinInterface,
        id: u32,
        set: bool,
        occ: Option<&Rc<dyn OccupantInterface>>,
    ) -> bool {
        if !set {
            return true;
        }
        let mut q = empty_query_09b();
        if !ctx().residential_sim().get_hospital_query_data(occ, &mut q) {
            return false;
        }
        Self::set_performance_meter_value(Some(win), id, f32::from_bits(q.budget_value_44))
    }

    /// Get: returns true. Reads usage and capacity from the landfill developer (slot 10) and shows them on the usage meter.
    pub fn set_or_get_landfill_usage(win: &dyn WinInterface, id: u32, set: bool, _x: i32, _z: i32) -> bool {
        if !set {
            return true;
        }
        let (mut used, mut cap) = (0u32, 0u32);
        ctx().landfill_developer().get_landfill_usage(&mut used, &mut cap);
        Self::set_performance_meter_value(Some(win), id, usage_meter_value(used, cap))
    }

    /// Get: returns true. Efficiency is the current occupant efficiency from the pollution simulator (slot 57); the meter uses `(float)(u32)(i64)(efficiency * 100.0)`.
    pub fn set_or_get_incinerator_efficiency(
        win: &dyn WinInterface,
        id: u32,
        set: bool,
        occ: Option<&Rc<dyn OccupantInterface>>,
    ) -> bool {
        if !set {
            return true;
        }
        let mut e = Percentage::default();
        ctx().pollution_sim().get_current_occupant_efficiency(occ, &mut e);
        Self::set_performance_meter_value(Some(win), id, incinerator_meter_value(percentage_f32_09b(e)))
    }

    /// Get: returns true. Reads the maximum (slot 54) and current (slot 55) values. If current is above the percentage-zero threshold, the value is current / maximum; otherwise 0. The meter caps it at 1.0; NaN passes.
    pub fn set_or_get_recycling_center_efficiency(
        win: &dyn WinInterface,
        id: u32,
        set: bool,
        occ: Option<&Rc<dyn OccupantInterface>>,
    ) -> bool {
        if !set {
            return true;
        }
        let ps = ctx().pollution_sim();
        let (mut max, mut cur) = (Percentage::default(), Percentage::default());
        ps.get_recycling_center_max_capacity(occ, &mut max);
        ps.get_recycling_center_current_capacity(occ, &mut cur);
        let v = recycling_meter_value(percentage_f32_09b(cur), percentage_f32_09b(max));
        Self::set_performance_meter_value(Some(win), id, v)
    }

    /// Get: returns true. Efficiency is the current plant efficiency percentage of the power simulator (slot 45), shown on the meter.
    pub fn set_or_get_waste_to_energy_efficiency(
        win: &dyn WinInterface,
        id: u32,
        set: bool,
        occ: Option<&Rc<dyn OccupantInterface>>,
    ) -> bool {
        if !set {
            return true;
        }
        let v = ctx().power_sim().get_current_plant_efficiency_percent(occ);
        Self::set_performance_meter_value(Some(win), id, v)
    }
}

/// The local tQueryData of Set/GetSchool/HospitalGrade: the original zeroes the string and a few
/// fields and leaves the rest uninitialized; here everything starts at zero.
fn empty_query_09b() -> ResidentialSimulatorQueryData {
    ResidentialSimulatorQueryData {
        name: EngineString::new(),
        f20: 0,
        property_a_28: 0,
        property_b_2c: 0,
        tract_quotient_30: 0,
        tract_ceil_quotient_34: 0,
        property_c_38: 0,
        float_property_3c: 0.0,
        budget_factor_40: 0.0,
        budget_value_44: 0,
        budget_factor_48: 0.0,
        budget_value_4c: 0,
    }
}

// The query dialog installs this as the window's message procedure.
impl av_win::win::WinProcInterface for QueryDialogWinProc {
    /// Handles window messages for the query dialog.
    fn do_win_proc_message(&self, win: &dyn WinInterface, msg: &mut av_win::message::Message) -> bool {
        self.do_win_proc_message_impl(win, msg)
    }
}

use framework::x86::cvttss2si64 as cvtt_i64_09b;

/// The float of an `Percentage` (the original reads `movss` from the address).
fn percentage_f32_09b(p: Percentage) -> f32 {
    p.0
}

/// LTEXT of the water pump (group 0xea5524eb): without problem 0x2a5d4f3b, with 0x0a5d4f43.
pub const PUMP_CONDITION_TEXTS: [u32; 2] = [0x2a5d_4f3b, 0x0a5d_4f43];
/// Property with the key of the landmark's tribute text (-1436802054).
pub const PROP_LANDMARK_HOMAGE: u32 = 0xaa5c_23fa;
/// Default text of the neighbor city's name: cSLString(0x6a231eaa, 0x0a8e15f9).
pub const NEIGHBOR_NO_CITY_TEXT: (u32, u32) = (0x6a23_1eaa, 0x0a8e_15f9);
/// Base of the `DealTypes` asked of `FindDeals`: `0x4773ffe0 + 2 * (commodity - 1)` and the +1.
pub const NEIGHBOR_DEAL_TYPE_BASE: u32 = 0x4773_ffe0;
/// LTEXT of "there is a deal" (0xca5d4f33) and of "there is none" (0x6a5d4f37).
pub const NEIGHBOR_DEAL_EXISTS_TEXTS: [u32; 2] = [0x6a5d_4f37, 0xca5d_4f33];
/// LTEXT of the deal's direction: (first list, commodity 3), (first, other),
/// (second, 3), (second, other).
pub const NEIGHBOR_DEAL_DIRECTION_TEXTS: [u32; 4] = [0x8a5d_4f4b, 0x0a5d_4f4f, 0xaa5d_4f47, 0x6a5d_4f54];

/// cSLString(group, id, true) as text (avenue's `sl_string_load`; without the resource, empty).
fn sl_text_09b(group: u32, id: u32) -> String {
    crate::app_statics::sl_string_load(group, id, true).unwrap_or_default()
}

/// The deals found for a connection type: (deals, whether the first search came back empty, commodity).
type DealSearch = (Vec<Rc<dyn NeighborDealInterface>>, bool, i32);

/// `FindDeals` of the connection's type (spNeighborsSim slot 30) for the city: types 0x4773ffe0 +
/// 2*(commodity-1) and, if empty, the next one. `None` if the commodity is not in 1..3.
fn neighbor_deals_09b(
    ty: NeighborsSimulator_ConnectionType,
    city: &Rc<dyn RegionalCityInterface>,
) -> Option<DealSearch> {
    let ns = ctx().neighbors_sim();
    let c = convert_connection_type_to_commodity_type(ty.0.cast_signed());
    let k = (c.cast_unsigned()).wrapping_sub(1);
    if k > 2 {
        return None;
    }
    let mut list = Vec::new();
    ns.find_deals_of_type_to_city(NeighborsSimulator_DealType(NEIGHBOR_DEAL_TYPE_BASE + 2 * k), Some(city), &mut list);
    if !list.is_empty() {
        return Some((list, true, c));
    }
    ns.find_deals_of_type_to_city(
        NeighborsSimulator_DealType(NEIGHBOR_DEAL_TYPE_BASE + 2 * k + 1),
        Some(city),
        &mut list,
    );
    Some((list, false, c))
}

impl ViewInputControlQuery {
    /// Same as waste-to-energy: the current plant efficiency of the power simulator (slot 45).
    pub fn set_or_get_power_plant_efficiency(
        win: &dyn WinInterface,
        id: u32,
        set: bool,
        occ: Option<&Rc<dyn OccupantInterface>>,
    ) -> bool {
        if !set {
            return true;
        }
        let v = ctx().power_sim().get_current_plant_efficiency_percent(occ);
        Self::set_performance_meter_value(Some(win), id, v)
    }

    /// Get: returns true. Water producer info is fetched from the plumbing simulator (slot 24) only for the efficiency output. If that fails, returns false; otherwise shows the meter with it.
    pub fn set_or_get_water_building_efficiency(
        win: &dyn WinInterface,
        id: u32,
        set: bool,
        occ: Option<&Rc<dyn OccupantInterface>>,
    ) -> bool {
        if !set {
            return true;
        }
        let mut e = Percentage::default();
        let ps = ctx().plumbing_sim();
        if !ps.get_water_producer_info(occ, None, None, Some(&mut e), None, None) {
            return false;
        }
        Self::set_performance_meter_value(Some(win), id, percentage_f32_09b(e))
    }

    /// Get: returns true. Water producer info is fetched only for its pump flag; if that fails, returns false.
    /// Otherwise sets the static control to the localized text for the flag's false value (0x2a5d4f3b) or true value (0x0a5d4f43).
    pub fn set_or_get_water_building_pump_condition(
        win: &dyn WinInterface,
        id: u32,
        set: bool,
        occ: Option<&Rc<dyn OccupantInterface>>,
    ) -> bool {
        if !set {
            return true;
        }
        let mut b = false;
        let ps = ctx().plumbing_sim();
        if !ps.get_water_producer_info(occ, None, None, None, Some(&mut b), None) {
            return false;
        }
        let t = sl_text_09b(QUERY_TEXT_GROUP, PUMP_CONDITION_TEXTS[usize::from(b)]);
        Self::set_static_control_text(Some(win), id, &t)
    }

    /// Get: returns true. Looks up the occupant's position cell and the transit switch query data (traffic simulator slot 35). No data or a first field of 0 gives 0; a second field of 0 gives 1; otherwise first / second as floats, capped at 1.0.
    pub fn set_or_get_transit_station_service_quality(
        win: &dyn WinInterface,
        id: u32,
        set: bool,
        occ: Option<&Rc<dyn OccupantInterface>>,
    ) -> bool {
        if !set {
            return true;
        }
        let occ = occ.expect("cISC4Occupant* (the original does not test)");
        let mut pos = [0f32; 3];
        occ.get_position(&mut pos);
        let (mut cx, mut cz) = (0, 0);
        ctx().city().position_to_cell(pos[0], pos[2], &mut cx, &mut cz);
        let mut q = TrafficSimulator_TransitSwitchQueryData::default();
        let ok = ctx().traffic_sim().get_transit_switch_query_data(cx.cast_unsigned(), cz.cast_unsigned(), &mut q);
        Self::set_performance_meter_value(
            Some(win),
            id,
            transit_meter_value(ok, q.int_0.cast_unsigned(), q.int_c.cast_unsigned()),
        )
    }

    /// Get: returns true. Reads the resource key of property 0xaa5c23fa as three u32s (type, group, instance); if the property is missing, returns false.
    /// Otherwise sets the static control to the text for that group and instance.
    pub fn set_or_get_landmark_homage(
        win: &dyn WinInterface,
        id: u32,
        set: bool,
        occ: Option<&Rc<dyn OccupantInterface>>,
    ) -> bool {
        if !set {
            return true;
        }
        let occ = occ.expect("cISC4Occupant* (the original does not test)");
        let Some(key) = property_resource_key_09b(occ.as_property_holder().as_ref(), PROP_LANDMARK_HOMAGE) else {
            return false;
        };
        let t = sl_text_09b(key[1], key[2]);
        Self::set_static_control_text(Some(win), id, &t)
    }

    /// Get: returns true. The default text is the string with group 0x6a231eaa and instance 0x0a8e15f9. If there is a city on the other side of the connection, its name replaces it.
    pub fn set_or_get_neighbor_connection_neighbor_city_name(
        win: &dyn WinInterface,
        id: u32,
        set: bool,
        x: i32,
        z: i32,
        ty: NeighborsSimulator_ConnectionType,
    ) -> bool {
        if !set {
            return true;
        }
        let mut s = EngineString::from_str(&sl_text_09b(NEIGHBOR_NO_CITY_TEXT.0, NEIGHBOR_NO_CITY_TEXT.1));
        if let Some(c) = Self::find_city_on_other_side_of_connection(ty, x, z) {
            c.get_city_name(&mut s);
        }
        Self::set_static_control_text(Some(win), id, s.as_str())
    }

    /// Get: returns true; without a city, returns false. Otherwise the mayor name is written into the text.
    pub fn set_or_get_neighbor_connection_neighbor_city_mayor_name(
        win: &dyn WinInterface,
        id: u32,
        set: bool,
        x: i32,
        z: i32,
        ty: NeighborsSimulator_ConnectionType,
    ) -> bool {
        if !set {
            return true;
        }
        let Some(c) = Self::find_city_on_other_side_of_connection(ty, x, z) else { return false };
        let mut s = EngineString::new();
        c.get_mayor_name(&mut s);
        Self::set_static_control_text(Some(win), id, s.as_str())
    }

    /// Get: returns true; without a city, returns false. A deal exists if any found deal has flag 2 set. Shows 0xca5d4f33 when there is a deal and 0x6a5d4f37 when there is not.
    pub fn set_or_get_neighbor_connection_deal_exists(
        win: &dyn WinInterface,
        id: u32,
        set: bool,
        x: i32,
        z: i32,
        ty: NeighborsSimulator_ConnectionType,
    ) -> bool {
        if !set {
            return true;
        }
        let Some(city) = Self::find_city_on_other_side_of_connection(ty, x, z) else { return false };
        let exists = match neighbor_deals_09b(ty, &city) {
            Some((list, _, _)) => list.iter().any(|d| d.check_flags_and(2)),
            None => false,
        };
        let t = sl_text_09b(QUERY_TEXT_GROUP, NEIGHBOR_DEAL_EXISTS_TEXTS[usize::from(exists)]);
        Self::set_static_control_text(Some(win), id, &t)
    }

    /// Get: returns true. With a city and commodity 1 to 3, the text depends on the deals found. The first deal gives 0x8a5d4f4b for commodity 3 and 0x0a5d4f4f otherwise; the second gives 0xaa5d4f47 or 0x6a5d4f54; no deals gives text id 0.
    /// The text goes to the control for the first deal with flag 2 set; without such a deal the text is empty. Returns the result of setting the static control text.
    pub fn set_or_get_neighbor_connection_deal_direction(
        win: &dyn WinInterface,
        id: u32,
        set: bool,
        x: i32,
        z: i32,
        ty: NeighborsSimulator_ConnectionType,
    ) -> bool {
        if !set {
            return true;
        }
        if let Some(city) = Self::find_city_on_other_side_of_connection(ty, x, z)
            && let Some((list, first, c)) = neighbor_deals_09b(ty, &city)
        {
            let tid = match (list.is_empty(), first, c == 3) {
                (true, _, _) => 0,
                (false, true, true) => NEIGHBOR_DEAL_DIRECTION_TEXTS[0],
                (false, true, false) => NEIGHBOR_DEAL_DIRECTION_TEXTS[1],
                (false, false, true) => NEIGHBOR_DEAL_DIRECTION_TEXTS[2],
                (false, false, false) => NEIGHBOR_DEAL_DIRECTION_TEXTS[3],
            };
            let t = sl_text_09b(QUERY_TEXT_GROUP, tid);
            if list.iter().any(|d| d.check_flags_and(2)) {
                return Self::set_static_control_text(Some(win), id, &t);
            }
        }
        Self::set_static_control_text(Some(win), id, "")
    }

    /// Current occupancy as an int: the occupant's capacity times its occupancy fraction, truncated.
    /// Returns 0 when the occupant has no lot or its building type is 0. The developer type, from the profile purpose and lot wealth, is looked up and its result is discarded.
    pub fn get_current_occupancy_value(occ: &dyn OccupantInterface) -> i32 {
        let mut pos = [0f32; 3];
        occ.get_position(&mut pos);
        let (mut cx, mut cz) = (0, 0);
        ctx().city().position_to_cell(pos[0], pos[2], &mut cx, &mut cz);
        let Some(lot) = ctx().lot_manager().get_lot(cx, cz, false) else {
            return 0;
        };
        let wealth = lot.get_occupant_wealth();
        let bt = lot.get_building_type(true);
        if bt == 0 {
            return 0;
        }
        let bds = ctx().building_development_sim();
        let profile = bds.get_building_profile(bt.cast_unsigned());
        let _ = bds.get_developer_type(BuildingOccupant_PurposeType(building_profile_purpose(&profile)), wealth);
        let f = lot.get_occupancy();
        let cap = Self::get_occupant_capacity(occ);
        cvtt_i64_09b(u64::from(cap).to_f32_lossy() * f).trunc::<i32>()
    }
}

/// Looks up the property by id and returns its resource key as three u32s: type, group and instance.
fn property_resource_key_09b(h: Option<&Rc<dyn PropertyHolderInterface>>, id: u32) -> Option<[u32; 3]> {
    let p = h.expect("AsPropertyHolder (the original does not test)").get_property(id)?;
    let v = p.get_property_value();
    assert!(
        !v.ref_uint32().is_null() && v.get_count() >= 3,
        "RefUint32 with fewer than 3 values (the original reads past it)"
    );
    let values = v.uint32_values();
    let (a, b, c) = (values[0], values[1], values[2]);
    Some([a, b, c])
}

/// LTEXT of the land value by `GetLandValue`: 1 (and the rest) 0x4a5fe266, 2 0x0a5fe260, 3 0xaa5fe249.
pub const LAND_VALUE_TEXTS: [u32; 3] = [0x4a5f_e266, 0x0a5f_e260, 0xaa5f_e249];
/// Window parameter of the wealth meter with the original left edge (0x8adc29d4).
pub const PARAM_WEALTH_METER_LEFT: u32 = 0x8adc_29d4;
/// IID of WinBMPInterface asked by the wealth meter's `GetChildAs` (`movl $0xc12cea13`).
pub const IID_WEALTH_METER_BMP: u32 = 0xc12c_ea13;
/// Wealth divisor used in the wealth meter (3.0).
pub const WEALTH_LEVELS: f32 = 3.0;

impl ViewInputControlQuery {
    /// Without an occupant, or on get, returns true. If the capacity is non-zero, shows it as an integer in the text. Always returns true.
    pub fn set_or_get_rci_building_max_occupancy(
        win: &dyn WinInterface,
        id: u32,
        set: bool,
        occ: Option<&Rc<dyn OccupantInterface>>,
    ) -> bool {
        let Some(occ) = occ else { return true };
        if !set {
            return true;
        }
        let cap = Self::get_occupant_capacity(&**occ).cast_signed();
        if cap != 0 {
            Self::set_static_control_text(Some(win), id, &format!("{cap}"));
        }
        true
    }

    /// Get: returns true. Without an occupant, lot, or wealth (zero), the meter is set to 1.0.
    /// Otherwise the child bitmap window (id 0xc12cea13) is moved. Its original left edge is kept in the window parameter 0x8adc29d4, created with the current left edge on first use. The new left edge is `l + (int)(w - min(1, wealth/3) * w)`, where `w = (float)(r - l)`, applied via `SetArea`.
    /// The meter shows `min(1.0, occupant wealth / wealth)`.
    pub fn set_or_get_rci_building_wealth_level(
        win: &dyn WinInterface,
        id: u32,
        set: bool,
        occ: Option<&Rc<dyn OccupantInterface>>,
    ) -> bool {
        if !set {
            return true;
        }
        let lot = occ.and_then(|o| ctx().lot_manager().get_occupant_lot(Some(o)));
        let Some(lot) = lot else { return Self::set_performance_meter_value(Some(win), id, 1.0) };
        let wealth = Self::get_building_wealth_07c(&*lot);
        let occ_wealth = lot.get_occupant_wealth().0;
        if wealth == 0 {
            return Self::set_performance_meter_value(Some(win), id, 1.0);
        }
        let w = u64::from(wealth).to_f32_lossy();
        if let Some(bmp) = win.get_child_as(id, IID_WEALTH_METER_BMP) {
            let mut area = bmp.get_area();
            if let Some(p) = bmp.get_param(PARAM_WEALTH_METER_LEFT) {
                area.left = p.borrow().get_i32().unwrap_or(area.left);
            } else {
                let v: av_win::rz::SharedVariant =
                    Rc::new(RefCell::new(framework::variant::VariantValue::Sint32(area.left)));
                bmp.set_param(PARAM_WEALTH_METER_LEFT, Some(v));
            }
            let x = w / WEALTH_LEVELS;
            let frac = if 1.0f32 < x { 1.0f32 } else { x };
            let width = area.right.wrapping_sub(area.left).to_f32_lossy();
            let left = cvtt_i32_07b(width - frac * width).wrapping_add(area.left);
            area.left = left;
            bmp.set_area_rect(&area);
        }
        let r = u64::from(occ_wealth).to_f32_lossy() / w;
        let v = if 1.0f32 < r { 1.0f32 } else { r };
        Self::set_performance_meter_value(Some(win), id, v)
    }

    /// Without an occupant, or when getting, returns true. Otherwise loads the localized `GetLandValue` text, with one string for level 2, another for level 3, and a shared string for all other levels, then returns true.
    pub fn set_or_get_rci_building_land_value(
        win: &dyn WinInterface,
        id: u32,
        set: bool,
        occ: Option<&Rc<dyn OccupantInterface>>,
    ) -> bool {
        let Some(occ) = occ else { return true };
        if !set {
            return true;
        }
        let t = match Self::get_land_value(&**occ) {
            2 => LAND_VALUE_TEXTS[1],
            3 => LAND_VALUE_TEXTS[2],
            _ => LAND_VALUE_TEXTS[0],
        };
        let s = crate::app_statics::load_string(QUERY_TEXT_GROUP, t).unwrap_or_default();
        Self::set_static_control_text(Some(win), id, &s);
        true
    }

    /// Without an occupant, or when getting, returns true. Otherwise the text is the `GetRatingIn3DegreesFromPercent` of `GetMayorRatingPercent`; returns true.
    pub fn set_or_get_residential_building_mayor_approval(
        win: &dyn WinInterface,
        id: u32,
        set: bool,
        occ: Option<&Rc<dyn OccupantInterface>>,
    ) -> bool {
        let Some(occ) = occ else { return true };
        if !set {
            return true;
        }
        let pct = Self::get_mayor_rating_percent(&**occ);
        let s = Self::rating_in_3_degrees_from_percent(pct).unwrap_or_else(EngineString::new);
        Self::set_static_control_text(Some(win), id, s.as_str());
        true
    }

    /// Getting returns true. Otherwise the static control text is set to a yes or no label, depending on whether the occupant is powered (`IsOccupantPowered`).
    pub fn set_or_get_occupant_is_powered(
        win: &dyn WinInterface,
        id: u32,
        set: bool,
        occ: Option<&Rc<dyn OccupantInterface>>,
    ) -> bool {
        if !set {
            return true;
        }
        let b = ctx().power_sim().is_occupant_powered(occ);
        let t = sl_text_09b(QUERY_TEXT_GROUP, NEIGHBOR_DEAL_EXISTS_TEXTS[usize::from(b)]);
        Self::set_static_control_text(Some(win), id, &t)
    }

    /// Same as the powered check, but using `IsBuildingWatered` to choose the yes or no label.
    pub fn set_or_get_occupant_is_watered(
        win: &dyn WinInterface,
        id: u32,
        set: bool,
        occ: Option<&Rc<dyn OccupantInterface>>,
    ) -> bool {
        if !set {
            return true;
        }
        let b = ctx().plumbing_sim().is_building_watered(occ);
        let t = sl_text_09b(QUERY_TEXT_GROUP, NEIGHBOR_DEAL_EXISTS_TEXTS[usize::from(b)]);
        Self::set_static_control_text(Some(win), id, &t)
    }
}

impl av_win::win::WinProcInterface for LegendDialogWinProc {
    /// Window message handler for the legend dialog.
    fn do_win_proc_message(&self, win: &dyn WinInterface, msg: &mut av_win::message::Message) -> bool {
        self.do_win_proc_message_with(win, msg, &LegendCallees)
    }
}

/// Message that the legend's `DoWinProcMessage` handles when the window is the legend itself
/// (`GetID` == `LEGEND_WIN_ID`): puts the route buttons back to their initial state.
pub const LEGEND_RESET_MSG: u32 = 0xa2bf_8ad5;
/// Type-3 message id the legend handles: its 64-bit id field is compared against this constant.
pub const LEGEND_BUTTON_MSG: u64 = 0x2872_59f6;
/// ID of the legend window.
pub const LEGEND_WIN_ID: u32 = 0x0bb0_f5e7;
/// Route buttons that exclude each other.
pub const LEGEND_ROUTE_BTN_A: u32 = 0xabb0_f65f;
pub const LEGEND_ROUTE_BTN_B: u32 = 0xebb0_f666;
/// The button that minimizes the legend, and the one that restores it.
pub const LEGEND_MINIMIZE_BTN: u32 = 0xebb9_1356;
pub const LEGEND_RESTORE_BTN: u32 = 0x4bb9_2c1f;
/// Buttons that only trigger a path update.
pub const LEGEND_UPDATE_PATHS_BTNS: [u32; 9] =
    [1, 0x2bb0_f616, 0x2bb9_131f, 0x4bb0_f628, 0x4bb9_1326, 0x4c08_1783, 0x6bb9_1318, 0xabb0_f639, 0xebb0_f630];

/// The direct (non-virtual) calls of the legend's `DoWinProcMessage`; the test logs them.
pub trait LegendDialogCallees {
    /// Sets a button's toggle state (on or off) on the given window.
    fn set_button_toggle_state(&self, win: &dyn WinInterface, id: u32, on: bool);
    /// Updates the paths for this query.
    fn update_paths(&self, q: &ViewInputControlQuery);
    /// Minimizes or restores the legend, according to the flag.
    fn set_legend_minimized(&self, q: &ViewInputControlQuery, minimized: bool);
}

/// The real functions.
pub struct LegendCallees;
impl LegendDialogCallees for LegendCallees {
    fn set_button_toggle_state(&self, win: &dyn WinInterface, id: u32, on: bool) {
        av_win::controls::utils::set_button_toggle_state(win, id, on);
    }
    fn update_paths(&self, q: &ViewInputControlQuery) {
        q.update_paths();
    }
    fn set_legend_minimized(&self, q: &ViewInputControlQuery, minimized: bool) {
        q.set_legend_minimized(minimized);
    }
}

impl LegendDialogWinProc {
    /// The owner, held in `query`: the original does not test null.
    fn owner(&self) -> Rc<ViewInputControlQuery> {
        self.query
            .borrow()
            .as_ref()
            .and_then(std::rc::Weak::upgrade)
            .expect("+0x10 cSC4ViewInputControlQuery (the original does not test)")
    }

    /// Window message handler for the legend dialog. Always returns 0.
    /// A message of type 0xa2bf8ad5 for the legend window turns button A on and B off.
    /// A type-3 message whose 64-bit id equals 0x287259f6 is matched by exact equality on its 64-bit payload. Buttons A and B exclude each other and update the paths. Minimize sets the legend minimized; restore shows the legend and hides the minimized one, if both exist. Buttons in the update-paths list only update the paths.
    pub fn do_win_proc_message_with(
        &self,
        win: &dyn WinInterface,
        msg: &av_win::message::Message,
        c: &dyn LegendDialogCallees,
    ) -> bool {
        if msg.msg_type == LEGEND_RESET_MSG {
            if win.get_id() == LEGEND_WIN_ID {
                c.set_button_toggle_state(win, LEGEND_ROUTE_BTN_A, true);
                c.set_button_toggle_state(win, LEGEND_ROUTE_BTN_B, false);
            }
            return false;
        }
        if msg.msg_type != 3 || msg.p1 != LEGEND_BUTTON_MSG {
            return false;
        }
        let id = msg.p2;
        if id == u64::from(LEGEND_ROUTE_BTN_A) || id == u64::from(LEGEND_ROUTE_BTN_B) {
            let a = id == u64::from(LEGEND_ROUTE_BTN_A);
            c.set_button_toggle_state(win, LEGEND_ROUTE_BTN_A, a);
            c.set_button_toggle_state(win, LEGEND_ROUTE_BTN_B, !a);
            c.update_paths(&self.owner());
        } else if id == u64::from(LEGEND_MINIMIZE_BTN) {
            c.set_legend_minimized(&self.owner(), true);
        } else if id == u64::from(LEGEND_RESTORE_BTN) {
            let q = self.owner();
            let l = q.legend.borrow().clone();
            let m = q.legend_min.borrow().clone();
            if let (Some(l), Some(m)) = (l, m) {
                l.show_window();
                m.hide_window();
            }
        } else if LEGEND_UPDATE_PATHS_BTNS.iter().any(|&b| u64::from(b) == id) {
            c.update_paths(&self.owner());
        }
        false
    }
}

/// Traffic type tables (travel type and name text) for network occupant traffic info, copied from the shared type-name strings. Tables A and B are name lists; table C is a 16-byte constant. A zero id ends a table.
pub const TRAFFIC_TABLE_A: [(u32, u32); 7] = [
    (0, 0x2b8b_39fe),
    (1, 0x2b8b_3a10),
    (2, 0x8b8b_3a1a),
    (4, 0x8b8b_3ab4),
    (7, 0x2bc7_e0d2),
    (8, 0xcc05_a60f),
    (9, 0),
];
pub const TRAFFIC_TABLE_B: [(u32, u32); 3] = [(3, 0x4b8b_4693), (5, 0xcb8c_5c08), (9, 0)];
/// The rail query rows with a Monorail row added after the original's two (see [`rail_traffic_table`]).
pub const TRAFFIC_TABLE_B_WITH_MONORAIL: [(u32, u32); 4] =
    [(3, 0x4b8b_4693), (5, 0xcb8c_5c08), (8, 0xcc05_a60f), (9, 0)];
pub const TRAFFIC_TABLE_C: [(u32, u32); 2] = [(6, 0xab8b_3a4a), (9, 0)];

/// The rows a rail network's traffic query lists: with the Monorail row when the `transit_network_types` rule lets
/// Rail carry Monorail's transit (the two network types share a transit bit); else the original's.
#[must_use]
pub fn rail_traffic_table() -> &'static [(u32, u32)] {
    let rail_carries_monorail = framework::extension::rules::with_current(|rules| {
        rules.transit_network_types[1] & rules.transit_network_types[9] != 0
    });
    if rail_carries_monorail { &TRAFFIC_TABLE_B_WITH_MONORAIL } else { &TRAFFIC_TABLE_B }
}

/// The total edge density is a u16 field of the traffic simulator's density struct. The interface crate only sees that type as `dyn Any`, so it accepts a `u16` stored in the Any, as the test fakes return. The real struct is not implemented yet.
pub fn edge_density_total(d: &TrafficSimulator_TrafficEdgeDensity) -> u16 {
    // Total edge density (u16).
    d.total
}

fn set_text(s: &mut EngineString, t: &str) {
    *s = EngineString::from_str(t);
}

/// `SL::spMS2` as MessageServer2Interface.
fn sl_ms2() -> Option<Rc<dyn framework::message2::MessageServer2Interface>> {
    ctx().try_ms2()
}

/// Reads a string property from the holder into the output. Returns true only when the property is a
/// char array or an Object holding a string; other types are converted and return false.
/// Unlike the original game, the variant's string accessor here does not return a bool, so the result
/// comes from the type. An Object counts as false, since exemplar properties never store one.
pub fn get_property_string(h: &dyn PropertyHolderInterface, id: u32, out: &mut EngineString) -> bool {
    let Some(p) = h.get_property(id) else { return false };
    let v = p.get_property_value();
    v.get_val_string(out);
    v.get_type() == 0x800e
}

/// Shared body for the property and flora occupant summary lookups.
fn occupant_summary(occ: &dyn OccupantInterface, s: &mut EngineString) -> bool {
    let h = occ.as_property_holder().expect("AsPropertyHolder (the original does not test)");
    if get_property_string(&*h, 0x899a_fbad, s) {
        return true;
    }
    if ::av_lib::sl_string::load_exemplar_string_from_holder(s, Some(&h), 0x8a41_6a99, None) {
        return true;
    }
    get_property_string(&*h, 0x20, s)
}

thread_local! {
    /// gpQueryOutputStream (file static): the query's debug stream.
    pub static GP_QUERY_OUTPUT_STREAM: RefCell<Option<Rc<dyn OStream>>> = const { RefCell::new(None) };
}

/// Debug output: the text is truncated to 511 bytes. If an output stream is set, the text is written to it as a zero-terminated string with no length prefix. Here the text already arrives formatted.
pub fn query_debug_output(text: &str) {
    let mut b = text.as_bytes();
    if b.len() > 511 {
        b = &b[..511];
    }
    // The vsnprintf buffer: the text and the '\0' (strlen stops at the first zero).
    let mut buf = [0u8; 512];
    buf[..b.len()].copy_from_slice(b);
    GP_QUERY_OUTPUT_STREAM.with(|s| {
        if let Some(s) = s.borrow().as_ref() {
            s.set_rz_char_str(std::ffi::CStr::from_bytes_until_nul(&buf).expect("the last byte is NUL"));
        }
    });
}

/// Result texts for outcome codes 0 through 27, in order.
pub const OUTCOME_STRINGS: [&str; 28] = [
    "unknown failure",
    "nothing to reoccupy",
    "monopoly piece",
    "no lot",
    "lot not ready",
    "no lot configuration",
    "wrong zone",
    "wrong purpose",
    "wrong wealth",
    "wrong style",
    "too steep",
    "no building big enough",
    "stage too small",
    "all buildings too big",
    "stage too big",
    "resident has different purpose",
    "resident has different wealth",
    "not bigger than existing stage",
    "historical",
    "just built recently",
    "not enough construction resources",
    "poor roads",
    "wrong land value",
    "no fire coverage",
    "no park",
    "no water",
    "no power",
    "success",
];

/// Sets the output to the text for the outcome. For values outside 0..27 the string is left unchanged.
pub fn outcome_string(outcome: i32, s: &mut EngineString) {
    if (0..28).contains(&outcome) {
        set_text(s, OUTCOME_STRINGS[outcome.wrap::<usize>()]);
    }
}

/// LegendDialogWinProc (sizeof 0x18).
#[derive(Default)]
pub struct LegendDialogWinProc {
    /// The reference count.
    pub ref_count: Cell<u32>,
    /// The owning query control (`DoWinProcMessage`).
    pub query: RefCell<Option<std::rc::Weak<ViewInputControlQuery>>>,
}

impl LegendDialogWinProc {
    /// No extra cleanup beyond the default.
    pub fn drop_d2(&mut self) {}

    /// Interface id 1 and the window-proc interface id (0x22e85d8e) return this object; the latter also adds a reference.
    pub fn query_interface(&self, iid: u32) -> bool {
        if iid != framework::object::IID_OBJECT && iid != IID_IGZ_WIN_PROC {
            return false;
        }
        self.add_ref();
        true
    }

    /// Increments the reference count and returns it.
    pub fn add_ref(&self) -> u32 {
        let n = self.ref_count.get().wrapping_add(1);
        self.ref_count.set(n);
        n
    }

    /// If the count is at least 2, it is decremented and returned. Otherwise the destructor runs through `delete` and 0 is returned.
    pub fn release(&self, delete: impl FnOnce()) -> u32 {
        let n = self.ref_count.get();
        if n >= 2 {
            self.ref_count.set(n - 1);
            return n - 1;
        }
        delete();
        0
    }
}

#[derive(Default)]
pub struct QueryDialogWinProc {
    /// The counter.
    pub ref_count: Cell<u32>,
    /// The dialog window (with an added reference).
    pub win: RefCell<Option<Rc<dyn WinInterface>>>,
    /// The occupant (with an added reference).
    pub occupant: RefCell<Option<Rc<dyn OccupantInterface>>>,
}

impl QueryDialogWinProc {
    /// Creates the query dialog window proc from the window. The count and occupant start at zero. The window gets two references: one `Rc` here, and the second has no equivalent here.
    pub fn new(win: Rc<dyn WinInterface>) -> Self {
        let s = Self::default();
        *s.win.borrow_mut() = Some(win);
        s
    }

    /// Drops the window and base references. In this port the `Rc`'s drop does this.
    pub fn drop_d2(&mut self) {
        self.win.borrow_mut().take();
    }

    /// Interface id 0x452294aa returns the dialog's own sub-interface, and 0x22e85d8e returns the window-proc interface, both with a reference added. Other ids go to the base object, which only answers interface 1.
    pub fn query_interface(&self, iid: u32) -> bool {
        if iid != IID_IGZ_MESSAGE_TARGET2 && iid != IID_IGZ_WIN_PROC && iid != framework::object::IID_OBJECT {
            return false;
        }
        self.add_ref();
        true
    }

    /// Adds a reference through the base object.
    pub fn add_ref(&self) -> u32 {
        let n = self.ref_count.get().wrapping_add(1);
        self.ref_count.set(n);
        n
    }

    /// Releases a reference through the base object. The drop at zero is handled by the `Rc`'s drop.
    pub fn release(&self) -> u32 {
        let n = self.ref_count.get();
        if n >= 2 {
            self.ref_count.set(n - 1);
            return n - 1;
        }
        self.ref_count.set(0);
        0
    }

    /// Replaces the occupant, releasing the previous one. Null gives false. Otherwise stores it with an added reference and returns true.
    pub fn set_occupant(&self, occ: Option<&Rc<dyn OccupantInterface>>) -> bool {
        self.occupant.borrow_mut().take();
        let Some(o) = occ else { return false };
        *self.occupant.borrow_mut() = Some(o.clone());
        true
    }

    /// Handles any message; always returns true.
    pub fn do_message(&self, _msg: &framework::message2::MessageRef) -> bool {
        true
    }

    /// Ends the modal dialog. Posts the end-of-modal message to the window manager with the window and the code, then releases the window. If the second reference is still held, it is cleared and released too. If an occupant is held, it is released and cleared. Returns 0.
    /// Without a window this would dereference null, so here it panics.
    pub fn end_dialog(&self, code: u32) -> bool {
        let win = self.win.borrow().clone().expect("+0x20 window (the original does not test)");
        let wm = av_win::services::wm().expect("RZ::WM()");
        wm.win_msg_post(15, av_win::win::handle_of(Some(&win)), u64::from(code));
        drop(win);
        self.win.borrow_mut().take();
        self.occupant.borrow_mut().take();
        false
    }
}

/// QueryMessageFilter (sizeof 0x8): stateless.
#[derive(Default)]
pub struct QueryMessageFilter;

impl QueryMessageFilter {
    /// Never answers any interface id; returns false.
    pub fn query_interface(&self, _iid: u32) -> bool {
        false
    }
    /// Returns 1 without counting.
    pub fn add_ref(&self) -> u32 {
        1
    }
    /// Returns 0 without counting.
    pub fn release(&self) -> u32 {
        0
    }
}

// =============================================================================================
// Static functions of cSC4ViewInputControlQuery (sheet R7-O0-07b): the Get*Subjective*, the
// pickers and DescribeDemand. In the original they are `static` (rdi = first argument, no this).
// =============================================================================================

use framework::x86::cvttss2si as cvtt_i32_07b;

/// Output of a response curve for a value. This type stores only the points, so the value is computed by `av_lib::response_curve`, the same shortcut as in the growth developer code.
fn curve_output_07b(c: &ResponseCurve, x: f32) -> f32 {
    let pts: Vec<::av_lib::response_curve::CurveControlPoint> =
        c.data.iter().map(|d| ::av_lib::response_curve::CurveControlPoint { x: d.x, y: d.y }).collect();
    let mut lc = ::av_lib::response_curve::ResponseCurve::new();
    lc.set_data(&pts);
    lc.get_output_value(x)
}

/// The thresholds of an opinion type, read from the developer with `get_subjective_thresholds`.
fn thresholds_07b(dev: &::av_sim::growth_developer::GrowthDeveloper, kind: i32) -> (i32, i32) {
    let (mut lo, mut hi) = (0, 0);
    GrowthDeveloperInterface::get_subjective_thresholds(dev, kind, &mut lo, &mut hi);
    (lo, hi)
}

/// The "grade" pattern (school, hospital: high is good): without a curve, (0, 1); otherwise `v = (int)curve(x)`,
/// `lo > v` gives (-v, 0), `hi <= v` gives (v / 2, 2), the rest (0, 1).
fn grade_07b(lo: i32, hi: i32, v: Option<i32>, out: &mut i32) -> i32 {
    let (o, r) = match v {
        Some(v) if lo > v => (v.wrapping_neg(), 0),
        Some(v) if hi <= v => (v / 2, 2),
        None | Some(_) => (0, 1),
    };
    *out = o;
    r
}

/// The "level" pattern (crime, trip: high is bad): like [`grade_07b`] with the returns 0 and 2 swapped.
fn level_07b(lo: i32, hi: i32, v: Option<i32>, out: &mut i32) -> i32 {
    let (o, r) = match v {
        Some(v) if lo > v => (v.wrapping_neg(), 2),
        Some(v) if hi <= v => (v / 2, 0),
        None | Some(_) => (0, 1),
    };
    *out = o;
    r
}

/// Subjective pollution score for the growth developer, using type 0 thresholds. For each pollution curve present, the grid for that index is read and its value at the position is passed through the curve. The running total is converted to an integer after each addition.
/// A quirk is kept as-is: in the type-2 branch the grid is read but its value is discarded. If curve 3 is present, the code jumps to it, reading grid 3 and adding it; otherwise it ends. Curve 2 is never entered.
/// A total below lo gives (-sum, 2), below hi gives (0, 1), otherwise (sum/2, 0).
pub fn get_subjective_pollution(
    dev: &::av_sim::growth_developer::GrowthDeveloper,
    x: i32,
    z: i32,
    out: &mut i32,
) -> i32 {
    let (lo, hi) = thresholds_07b(dev, 0);
    let mut sum = 0i32;
    let curves = dev.pollution_curves.borrow();
    let ps = || ctx().pollution_sim();
    let read = |i: usize| -> u16 {
        (ps()
            .get_pollution_grid(PollutionSimulator_PollutionType(i.trunc::<u32>()))
            .expect("null pollution grid (the original does not test it)")
            .get_cell_value(x, z))
        .cast_unsigned()
    };
    let mut i = 0usize;
    while i != 4 {
        if curves[i].is_some() {
            loop {
                let v = read(i);
                if i != 2 {
                    let c = curves[i].as_ref().unwrap();
                    sum = cvtt_i32_07b(sum.to_f32_lossy() + curve_output_07b(c, f32::from(v)));
                    break;
                }
                i = 3;
                if curves[3].is_none() {
                    break;
                }
            }
        }
        i += 1;
    }
    let (o, r) = if sum < lo {
        (sum.wrapping_neg(), 2)
    } else if sum < hi {
        (0, 1)
    } else {
        (sum / 2, 0)
    };
    *out = o;
    r
}

/// Subjective garbage score for the growth developer, using type 1 thresholds. Without the pollution curve for index 2 the value is 0. Otherwise it is the curve applied to the grid 2 value at (x, z).
/// A value below lo gives (-v, 2), below hi gives (0, 1), otherwise (v/2, 0).
pub fn get_subjective_garbage(dev: &::av_sim::growth_developer::GrowthDeveloper, x: i32, z: i32, out: &mut i32) -> i32 {
    let (lo, hi) = thresholds_07b(dev, 1);
    let curves = dev.pollution_curves.borrow();
    let v = match curves[2].as_ref() {
        None => 0,
        Some(c) => {
            let g = ctx()
                .pollution_sim()
                .get_pollution_grid(PollutionSimulator_PollutionType(2))
                .expect("null pollution grid 2 (the original does not test it)");
            cvtt_i32_07b(curve_output_07b(c, f32::from(g.get_cell_value(x, z).cast_unsigned())))
        }
    };
    let (o, r) = if v < lo {
        (v.wrapping_neg(), 2)
    } else if v < hi {
        (0, 1)
    } else {
        (v / 2, 0)
    };
    *out = o;
    r
}

/// Maps the residential simulator's float value to a subjective school grade, using type-2 thresholds and a curve.
pub fn get_subjective_school_grade(
    dev: &::av_sim::growth_developer::GrowthDeveloper,
    x: i32,
    z: i32,
    out: &mut i32,
) -> i32 {
    let (lo, hi) = thresholds_07b(dev, 2);
    let v = dev.school_grade_curve.borrow().as_ref().map(|c| {
        let g = ctx()
            .residential_sim()
            .get_school_average_grade_map()
            .expect("residential slot 39 null (the original does not test)");
        cvtt_i32_07b(curve_output_07b(c, g.get_cell_value(x, z)))
    });
    grade_07b(lo, hi, v, out)
}

/// Maps the residential simulator's float value to a subjective hospital grade, using type-3 thresholds and a curve.
pub fn get_subjective_hospital_grade(
    dev: &::av_sim::growth_developer::GrowthDeveloper,
    x: i32,
    z: i32,
    out: &mut i32,
) -> i32 {
    let (lo, hi) = thresholds_07b(dev, 3);
    let v = dev.hospital_grade_curve.borrow().as_ref().map(|c| {
        let g = ctx()
            .residential_sim()
            .get_hospital_average_grade_map()
            .expect("residential slot 40 null (the original does not test)");
        cvtt_i32_07b(curve_output_07b(c, g.get_cell_value(x, z)))
    });
    grade_07b(lo, hi, v, out)
}

/// Maps the crime grid value (u8 per cell) to a subjective crime level, using type-4 thresholds and a curve.
pub fn get_subjective_crime_level(
    dev: &::av_sim::growth_developer::GrowthDeveloper,
    x: i32,
    z: i32,
    out: &mut i32,
) -> i32 {
    let (lo, hi) = thresholds_07b(dev, 4);
    let v = dev.crime_curve.borrow().as_ref().map(|c| {
        let g = ctx().crime_sim().get_crime_grid().expect("crimeGrid null (the original does not test)");
        cvtt_i32_07b(curve_output_07b(c, f32::from(g.get_cell_value(x, z))))
    });
    level_07b(lo, hi, v, out)
}

/// Subjective traffic level using type-5 thresholds. Without a curve it returns 1 and leaves the output untouched.
/// With a curve: t is the commercial traffic value (u8), v = curve(t) and w = curve(t + 1). If v is below the low threshold, it writes (int)-v and returns (v > w) * 2. If v is at or above the high threshold, it writes (int)(0.5 * v) and returns !(v > w) * 2. Otherwise it returns 1 without writing. All comparisons are float.
pub fn get_subjective_traffic_level(
    dev: &::av_sim::growth_developer::GrowthDeveloper,
    x: i32,
    z: i32,
    out: &mut i32,
) -> i32 {
    let (lo, hi) = thresholds_07b(dev, 5);
    let c = dev.commercial_traffic_curve.borrow();
    let Some(c) = c.as_ref() else { return 1 };
    let t = u32::from(
        ctx()
            .traffic_sim()
            .get_commercial_traffic_map()
            .expect("traffic slot 9 null (the original does not test)")
            .get_cell_value(x, z),
    )
    .cast_signed();
    let v = curve_output_07b(c, t.to_f32_lossy());
    let w = curve_output_07b(c, (t + 1).to_f32_lossy());
    if lo.to_f32_lossy() > v {
        *out = cvtt_i32_07b(-v);
        i32::from(v > w) << 1
    } else if v >= hi.to_f32_lossy() {
        *out = cvtt_i32_07b(0.5f32 * v);
        i32::from(!(v > w)) << 1
    } else {
        1
    }
}

/// Subjective trip length using type-6 thresholds and a curve over the traffic trip-length value (u8). A value of 0 is treated as 255.0.
pub fn get_subjective_trip_length(
    dev: &::av_sim::growth_developer::GrowthDeveloper,
    x: i32,
    z: i32,
    out: &mut i32,
) -> i32 {
    let (lo, hi) = thresholds_07b(dev, 6);
    let v = dev.trip_length_curve.borrow().as_ref().map(|c| {
        let t = ctx()
            .traffic_sim()
            .get_trip_length_map()
            .expect("traffic slot 13 null (the original does not test)")
            .get_cell_value(x, z);
        let f = if t == 0 { 255.0f32 } else { f32::from(t) };
        cvtt_i32_07b(curve_output_07b(c, f))
    });
    level_07b(lo, hi, v, out)
}

/// Debug queries are enabled only when the debug functionality setting is on and shift, ctrl and alt are all held. The checks run in that order and stop at the first false.
pub fn is_debug_query_enabled() -> bool {
    if !ctx().sc4().get_debug_functionality_enabled() {
        return false;
    }
    let kb = av_win::services::wm().expect("RZ::WM()").get_keyboard();
    kb.is_key_down(0x10) && kb.is_key_down(0x11) && kb.is_key_down(0x12)
}

/// Returns `None` if there is no renderer.
/// Otherwise picks the occupant at (x, y) with the filter. If a model comes back and its owner is an occupant, that occupant is returned. The model is dropped at the end of the call.
pub fn pick_queriable_occupant(
    x: i32,
    y: i32,
    filter: Option<&Rc<dyn OccupantFilterInterface>>,
) -> Option<Rc<dyn OccupantInterface>> {
    let r = ctx().try_renderer()?.clone();
    let mut model: Option<Rc<dyn ModelInstanceInterface>> = None;
    if !r.pick(x, y, filter, &mut model) {
        return None;
    }
    let model = model.expect("Pick returned true without a model (the original does not test it)");
    let found = model.get_owner().and_then(|owner| av_iface::handle_occupant(&owner));
    drop(model);
    found
}

/// Plays sound kind 1 with the given id, the occupant's pointer truncated to its low 32 bits, and two zero arguments.
fn sound_system_play_07b(ss: &Rc<dyn sl::SndSysInterface>, kind: u32, id: u32, occ: &Rc<dyn OccupantInterface>) {
    let low = (Rc::as_ptr(occ).cast::<u8>() as usize).trunc::<u32>();
    ss.post_event_data(kind, id, low, 0, 0);
}

use av_iface::get_property_value as prop_u32_07b;

/// Query sound for an occupant without a lot / default (0xaa1dd397).
pub const QUERY_SOUND_DEFAULT: u32 = 0xaa1d_d397;
/// Query sound for an abandoned lot (`GetCondition` 4: 0x0a902434).
pub const QUERY_SOUND_ABANDONED: u32 = 0x0a90_2434;
/// Query sound for a lot in condition 2 or 3 (0xaa905ab9).
pub const QUERY_SOUND_CONDITION: u32 = 0xaa90_5ab9;

/// Plays the query sound for an occupant. Does nothing without an occupant or a sound system.
/// The id comes from the occupant's properties. With no lot it is 0xaa1dd397. With a lot, a condition check of 4 gives 0x0a902434. Otherwise the condition is checked again, and 2 (or 3 on a third check) gives 0xaa905ab9. Any failed case falls back to 0xaa1dd397.
/// The sound is then played on the sound system for this occupant.
pub fn play_occupant_query_sound(occ: Option<&Rc<dyn OccupantInterface>>) {
    let Some(occ) = occ else { return };
    let Some(ss) = ctx().try_ss() else { return };
    let holder = occ.as_property_holder().expect("AsPropertyHolder null (the original does not test)");
    let lot = ctx().lot_manager().get_occupant_lot(Some(occ));
    let mut id = 0u32;
    let mut prop = |pid: u32| prop_u32_07b(&*holder, pid, &mut id);
    let found = match &lot {
        None => prop(QUERY_SOUND_DEFAULT),
        Some(lot) => {
            if lot.get_condition().0 == 4 && prop(QUERY_SOUND_ABANDONED) {
                true
            } else {
                let special = lot.get_condition().0 == 2 || lot.get_condition().0 == 3;
                (special && prop(QUERY_SOUND_CONDITION)) || prop(QUERY_SOUND_DEFAULT)
            }
        }
    };
    if found {
        sound_system_play_07b(&ss, 1, id, occ);
    }
    drop(lot);
}

/// One value of the cell (x, z) from one of a type's developer maps (`get_developer_by_type`):
/// The max capacity and capacity maps come out with `movzwl`, the desirability map with `movswl`
/// (the three in the original's order).
fn demand_maps_07b(bds: &dyn BuildingDevelopmentSimulatorInterface, ty: u32, x: i32, z: i32) -> (i32, i32, i32) {
    let d = bds
        .get_developer_by_type(BuildingDevelopmentSimulator_DeveloperType(ty))
        .expect("GetDeveloper null (the original does not test)");
    let a = i32::from(d.get_max_capacity_map().expect("+0x80 null").get_cell_value(x, z));
    let b = i32::from(d.get_capacity_map().expect("+0x70 null").get_cell_value(x, z));
    let c = i32::from(d.get_desirability_map().expect("+0x68 null").get_cell_value(x, z));
    (a, b, c)
}

/// Appends a demand description for the cell at (x, z), chosen by zone type.
/// Zone types 1 to 3 use the residential demand maps 0x1010, 0x1020 and 0x1030 ('R demand'). Types 4 to 6 use only the desirability map among 0x3110, 0x3120, 0x3130, 0x3320 and 0x3330 ('Cs' or 'Co'). Types 7 to 9 use 0x4100, 0x4200, 0x4300 and 0x4400 ('I Demand').
pub fn describe_demand(x: i32, z: i32, s: &mut EngineString) {
    let bds = || ctx().building_development_sim();
    let zone = ctx().zone_manager().get_zone_type(x, z).cast_unsigned();
    let mut t = String::new();
    if zone <= 9 {
        if (14u32 >> zone) & 1 != 0 {
            let b = bds();
            let (a1, b1, c1) = demand_maps_07b(&*b, 0x1010, x, z);
            let (a2, b2, c2) = demand_maps_07b(&*b, 0x1020, x, z);
            let (a3, b3, c3) = demand_maps_07b(&*b, 0x1030, x, z);
            t = format!(
                "R demand mc$:{a1}, c$:{b1}, d$:{c1}\nR demand mc$$:{a2}, c$$:{b2}, d$$:{c2}\nR demand mc$$$:{a3}, c$$$:{b3}, d$$$:{c3}\n"
            );
        } else if (112u32 >> zone) & 1 != 0 {
            let b = bds();
            let d = |ty: u32| {
                i32::from(
                    b.get_developer_by_type(BuildingDevelopmentSimulator_DeveloperType(ty))
                        .expect("GetDeveloper null (the original does not test)")
                        .get_desirability_map()
                        .expect("+0x68 null")
                        .get_cell_value(x, z),
                )
            };
            let (c1, c2, c3, o2, o3) = (d(0x3110), d(0x3120), d(0x3130), d(0x3320), d(0x3330));
            t = format!("Cs demand: d$:{c1}; d$$:{c2}; d$$$:{c3}\nCo demand d$$:{o2}; d$$$:{o3}\n");
        } else if (896u32 >> zone) & 1 != 0 {
            let b = bds();
            let (a1, b1, c1) = demand_maps_07b(&*b, 0x4100, x, z);
            let (a2, b2, c2) = demand_maps_07b(&*b, 0x4200, x, z);
            let (a3, b3, c3) = demand_maps_07b(&*b, 0x4300, x, z);
            let (a4, b4, c4) = demand_maps_07b(&*b, 0x4400, x, z);
            t = format!(
                "I Demand mc$:{a1}, c$:{b1}, d$:{c1}\nI Demand mc$$d:{a2}, c$$d:{b2}, d$$d:{c2}\nI Demand mc$$m:{a3}, c$$m:{b3}, d$$m:{c3}; mc$$$:{a4}, c$$$:{b4}, d$$$:{c4}\n"
            );
        }
    }
    s.append(&t);
}

/// The original's printf `%.Nf` (macOS libc): non-finite values come out as "inf"/"-inf"/"nan" (the NaN without
/// sign); the rest is Rust's exact rounding, the same as printf's (ties to even).
fn cfmt_f_07b(v: f64, prec: usize) -> String {
    if v.is_nan() {
        "nan".to_string()
    } else if v.is_infinite() {
        if v > 0.0 { "inf".to_string() } else { "-inf".to_string() }
    } else {
        format!("{v:.prec$}")
    }
}

/// Zone name shown in the cell description.
fn zone_name_07b(zone: u32) -> &'static str {
    const N: [&str; 16] = [
        "None",
        "R#",
        "R##",
        "R###",
        "C#",
        "C##",
        "C###",
        "Ir",
        "Il",
        "Ih",
        "Military",
        "Airport",
        "Seaport",
        "Spaceport",
        "Landfill",
        "Plopped Bldg",
    ];
    N.get(zone as usize).copied().unwrap_or("Unknown")
}

/// Network abbreviation and travel label strings used by the cell description.
const NET_STRING_07B: [&str; 6] = ["Wk", "Rd", "Rl", "Su", "El", "Mo"];
const TRAVEL_STRING_07B: [&str; 9] = ["Wk", "Ca", "Bu", "Pt", "Tr", "Ft", "Su", "El", "Mo"];

/// The cell (x, z) of the flammability grid of `SL::spFlammabilitySim`: `GetFlammabilityGrid`
/// (slot 5) returns the address in av_iface, so the grid comes from the av_sim concrete struct.
fn flammability_cell_07b(x: i32, z: i32) -> u8 {
    let fs = ctx().flammability_sim();
    let g = ::av_sim::flammability_simulator::FlammabilitySimulator::concrete(&fs)
        .and_then(|f| f.flammability_grid_rc())
        .expect("flammability grid (the original does not test)");
    g.get_cell_value(x, z)
}

/// Describes a cell's zone, position and attributes, appending the text to the string. See [`describe_cell_with`] for details.
pub fn describe_cell(zone: u32, pos: &[f32; 3], s: &mut EngineString) {
    describe_cell_with(zone, pos, s, &flammability_cell_07b);
}

/// Body of `describe_cell` with the flammability value supplied by flam(x, z), the flammability grid value at that cell.
/// Order of work: convert the position to a cell; read the land value from the intrinsic map, the land value and its type (1 'Low', 2 'Medium', 3 'High', otherwise empty); read the terrain altitude as an integer; read the power supply value, using only its low byte; read air, water and garbage pollution and radioactivity, with flammability between them.
/// The text is formatted with the attachments (landfill in zone 14, the occupant's traffic, trip and jobs) and appended to the output at the end.
/// Known quirk: in the capacity loop, the volume for 'Mo' (index 5) is never written by the code, so it reads unset stack memory. Here it is taken as 0.0 instead of reproducing that garbage.
pub fn describe_cell_with(zone: u32, pos: &[f32; 3], s: &mut EngineString, flam: &dyn Fn(i32, i32) -> u8) {
    let (mut x, mut z) = (0i32, 0i32);
    ctx().city().position_to_cell(pos[0], pos[2], &mut x, &mut z);
    let lv = ctx().land_value_sim();
    let intrinsic = lv
        .get_intrinsic_land_value_map()
        .expect("intrinsic map null (the original does not test)")
        .get_cell_value(x, z);
    let total = lv.get_land_value(x, z);
    let lv_type = match lv.get_land_value_type(x, z) {
        1 => "Low",
        2 => "Medium",
        3 => "High",
        _ => "",
    };
    let zone_name = zone_name_07b(zone);
    let alt = ctx().terrain().get_altitude(pos[0], pos[2]);
    let powered = ctx().power_sim().get_supply_value(x, z).trunc::<u8>() != 0;
    let power = if powered { "Powered" } else { "Unpowered" };
    let ps = ctx().pollution_sim();
    let (mut air, mut water, mut garbage) = (0i32, 0i32, 0i32);
    ps.get_air_value(x.cast_unsigned(), z.cast_unsigned(), &mut air);
    ps.get_water_value(x.cast_unsigned(), z.cast_unsigned(), &mut water);
    ps.get_garbage_value(x.cast_unsigned(), z.cast_unsigned(), &mut garbage);
    let fl = flam(x, z);
    let rad = u8::from(ps.is_radioactive(x.cast_unsigned(), z.cast_unsigned()));
    let mut t = format!(
        "Zoned: {zone_name}\nLand Value {intrinsic}:{total} ({lv_type})\nAlt: {} Flam: {fl}\n{power}\nPollution: Air:{air} Water:{water} Garbage:{garbage} Rad?:{rad}",
        cvtt_i32_07b(alt)
    );
    if zone == 14 {
        let (mut used, mut cap) = (0u32, 0u32);
        ctx().landfill_developer().get_landfill_usage(&mut used, &mut cap);
        let r = used.to_f32_lossy() / cap.to_f32_lossy();
        let _ = writeln!(t, "Used landfill capacity: {}%", cfmt_f_07b(f64::from(r), 0));
    }
    let mut occ: Option<Rc<dyn OccupantInterface>> = None;
    let om = ctx().occupant_manager();
    if om.get_first_occupant_by_standard_city_cell(&mut occ, x, z, 0xc772_bf98) {
        let ts = ctx().traffic_sim();
        let mut cap = [0f32; 6];
        for (i, c) in cap.iter_mut().enumerate().skip(1) {
            *c = ts.get_capacity(TrafficSimulator_NetworkType(i.trunc::<i32>()), x, z);
        }
        let mut vol = [0f32; 9];
        for (i, v) in vol.iter_mut().enumerate() {
            let a = ts.get_traffic_edge_density_at(
                x.trunc::<u16>(),
                z.trunc::<u16>(),
                TrafficSimulator_TravelType(i.trunc::<u32>()),
                false,
            );
            let b = ts.get_traffic_edge_density_at(
                x.trunc::<u16>(),
                z.trunc::<u16>(),
                TrafficSimulator_TravelType(i.trunc::<u32>()),
                true,
            );
            *v = (i32::from(edge_density_total(&a)) + i32::from(edge_density_total(&b))).to_f32_lossy();
        }
        // -0xa0..-0x8c: 0, Ca+Tr, Pt+Ft, Su, El and index 5 never written (see the doc).
        let net = [0.0f32, vol[1] + vol[4], vol[3] + vol[5], vol[6], vol[7], 0.0];
        for i in 0..6 {
            if cap[i] != 0.0 {
                let c = net[i];
                let _ = write!(
                    t,
                    " {}: cap({}) vol({}) cong({})",
                    NET_STRING_07B[i],
                    cfmt_f_07b(f64::from(cap[i]), 0),
                    cfmt_f_07b(f64::from(c), 0),
                    cfmt_f_07b(f64::from(c / cap[i]), 1)
                );
            }
        }
        for i in 0..9 {
            if vol[i] != 0.0 {
                let _ = write!(t, " {}: {}", TRAVEL_STRING_07B[i], cfmt_f_07b(f64::from(vol[i]), 0));
            }
        }
        t.push(' ');
        drop(occ.take().expect("null occupant with a true return (the original does not test it)"));
    }
    let lm = ctx().lot_manager();
    if lm.get_lot(x, z, false).is_some() {
        let ts = ctx().traffic_sim();
        let trip =
            ts.get_trip_length_map().expect("trip-length map null (the original does not test)").get_cell_value(x, z);
        if trip == 0 {
            t.push_str("Trip length(n/a) ");
        } else {
            let scale = ts.get_trip_scale();
            let v = i32::from(trip).to_f32_lossy() / 255.0f32 * scale;
            let _ = write!(t, "Trip length({}) ", cfmt_f_07b(f64::from(v), 2));
        }
    }
    if let Some(lot) = lm.get_lot(x, z, false)
        && lot.get_travel_designate().is_none()
    {
        let ts = ctx().traffic_sim();
        let h = lot.as_property_holder();
        let j0 = ts.get_max_trip_capacity(h.as_ref(), 0);
        let j1 = ts.get_max_trip_capacity(h.as_ref(), 1);
        let j2 = ts.get_max_trip_capacity(h.as_ref(), 2);
        let _ = write!(t, "Jobs {j0}:{j1}:{j2}");
    }
    s.append(&t);
}

/// `(used * 100) / cap` in unsigned 32 bits (`imull $0x64` + `divl`).
fn pct_07b(used: u32, cap: u32) -> u32 {
    used.wrapping_mul(100) / cap
}

/// Reads a holder's property as a u32. Returns None if the property is not found.
fn prop_as_u32_07b(h: &dyn PropertyHolderInterface, id: u32) -> Option<u32> {
    h.get_property(id).map(|p| p.get_property_value().as_uint32_2())
}

/// Appends the building's description to the string, in this order: its profile (capacity as u16 and wealth), energy consumed and produced, incinerator capacities, garbage-energy and water-treatment figures with their usage from the matching properties, maximum energy (only in the garbage-energy block), recycling (rounded to the nearest hundredth with a float rounding trick), water consumed and produced, and degradation by age (float).
/// The format string 'Max power generated: %d%' followed by a newline has an invalid '%' sequence. On macOS printf prints the character after the '%', so the output ends with a newline in its place.
pub fn describe_building(occ: &Rc<dyn OccupantInterface>, s: &mut EngineString) {
    if let Some(b) = occ.as_building_occupant() {
        let p = b.get_building_profile();
        let cap = p.word_8.trunc::<u16>();
        if cap != 0 {
            s.append(&format!("Capacity: {cap}\n"));
        }
        match p.wealth {
            1 => s.append("Wealth $\n"),
            3 => s.append("Wealth $$$\n"),
            2 => s.append("Wealth $$\n"),
            _ => {}
        }
        drop(p);
        drop(b);
    }
    let pw = ctx().power_sim();
    let mut consumed = 0u32;
    if pw.get_occupant_power_consumed(Some(occ), &mut consumed) {
        s.append(&format!("Power consumed: {}\n", consumed.cast_signed()));
    }
    let (mut produced, mut used) = (0u32, 0u32);
    if pw.get_occupant_power_produced(Some(occ), &mut produced, &mut used) {
        s.append(&format!("Power produced: {}\n", produced.cast_signed()));
        if produced != 0 {
            s.append(&format!("Power capacity used: {}%\n", pct_07b(used, produced).cast_signed()));
        }
    }
    let h = occ.as_property_holder().expect("AsPropertyHolder null (the original does not test)");
    let ps = ctx().pollution_sim();
    let mut cap = 0u32;
    // The capacity stays in the same -0x2c(%rbp) across the three blocks.
    let capacity_block =
        |kind: u32, title: &str, prop: u32, used_title: &str, s: &mut EngineString, cap: &mut u32| -> bool {
            if !ps.get_current_capacity(kind, Some(occ), cap) {
                return false;
            }
            s.append(&format!("{title}: {}\n", (*cap).cast_signed()));
            if let Some(p) = h.get_property(prop)
                && *cap != 0
            {
                let v = p.get_property_value().as_uint32_2();
                s.append(&format!("{used_title}: {}%\n", pct_07b(v, *cap).cast_signed()));
            }
            true
        };
    capacity_block(0xa8eb_cf0c, "Incinerator Capacity", 0xa8fc_dba8, "Incinerator capacity used", s, &mut cap);
    if capacity_block(
        0x48eb_d0b1,
        "Waste to energy capacity",
        0x28fc_dbb0,
        "Waste to energy capacity used",
        s,
        &mut cap,
    ) {
        let mut max = 0u32;
        if prop_u32_07b(&*h, 0x08fd_1613, &mut max) {
            s.append(&format!("Max power generated: {}\n", max.cast_signed()));
        }
    }
    capacity_block(0xc8eb_d131, "Water treatment capacity", 0x08fc_db69, "Water treatment capacity used", s, &mut cap);
    let mut pct = Percentage(0.0);
    if ps.get_recycling_center_current_capacity(Some(occ), &mut pct) {
        let f = pct.0 * 100.0f32 + 12_582_912.0f32;
        let r = (f.to_bits().cast_signed()).wrapping_add(0xb4c0_0000u32.cast_signed());
        s.append(&format!("Recycling center % reduction: {r}%\n"));
    }
    if let Some(v) = prop_as_u32_07b(&*h, 0xc8ed_2d84)
        && v != 0
    {
        let pl = ctx().plumbing_sim();
        s.append(&format!("Water consumed: {}", v.cast_signed()));
        s.append(if pl.is_building_watered(Some(occ)) { " (watered)\n" } else { " (unwatered)\n" });
    }
    if let Some(v) = prop_as_u32_07b(&*h, 0x88ed_3303)
        && v != 0
    {
        let pl = ctx().plumbing_sim();
        let prod = pl.get_water_production(Some(occ));
        s.append(&format!("Water Produced: {prod}//{}\n", v.cast_signed()));
    }
    if let Some(p) = h.get_property(0xc910_b4cf) {
        let v = p.get_property_value().as_float32_2();
        if v > 0.0 {
            s.append(&format!("Age Degradation: {:0>2}%\n", cfmt_f_07b(f64::from(v) * 100.0, 2)));
        }
    }
}

#[cfg(test)]
mod tests_developer_types_and_notifications;

// The query view input control: occupant queries, routes, dialog controls and
// enumeration callbacks (sheet R7-O0-07c).
//
// Unlike the original game, the Release calls become the drop of the `Rc`s; the high bits of the
// `int` that some methods return (register garbage, `v & 0xffffff00 | b`) disappear: the caller only
// looks at `al`.
//

/// Localized text ids (in the group 0xea5524eb) for the nine travel types.
pub const TRAVEL_TYPE_STRINGS: [u32; 9] =
    [0x2b8b39fe, 0x2b8b3a10, 0x8b8b3a1a, 0xab8b3a26, 0x8b8b3ab4, 0xcb8c5c08, 0xab8b3a4a, 0x2bc7e0d2, 0xcc05a60f];
/// Localized text id for 'no trips', used when a trip volume summary is empty.
pub const TRIP_VOLUME_NONE: u32 = 0x2baa_b5c0;
/// Maps connection types 1 to 12 to commodity types. -1 means no commodity.
pub const CONNECTION_COMMODITY_TYPES: [i32; 12] = [-1, 3, 3, 1, 2, -1, -1, 3, -1, 3, -1, 3];
/// Interface id for the automaton, requested from the model's owner when picking an automaton.
pub const IID_AUTOMATON_07C: u32 = 0xa9b4_0f05;
/// IID of WinTextEditInterface (0x231a1c57) for Set/GetEditControlText.
pub const IID_IGZ_WIN_TEXT_EDIT: u32 = 0x231a_1c57;
/// IID of WinTextInterface (0x212cdc1f) for `SetStaticControlText`.
pub const IID_IGZ_WIN_TEXT: u32 = 0x212c_dc1f;
/// IID of WinSliderInterface (0x21325207) for `GetSliderControlValue`.
pub const IID_IGZ_WIN_SLIDER: u32 = 0x2132_5207;
/// IID of WinBMPInterface (0xc12cea13).
pub const IID_IGZ_WIN_BMP: u32 = 0xc12c_ea13;
/// IID of BufferInterface requested from `GetBMP` of `DrawPerformanceMeter` (0x20732180).
pub const IID_IGZ_BUFFER_07C: u32 = 0x2073_2180;
/// Interface id that value updates skip.
pub const IID_UPDATE_VALUE_SKIP: u32 = 0x8810;
/// Window parameter that holds the performance meter's float value.
pub const PARAM_PERFORMANCE_METER: u32 = 0xea56_3ab0;
/// The five window parameters cleared by the clear-filter routine, in order.
pub const CLEAR_FILTER_PARAMS: [u32; 5] = [0xea56_3ab0, 0x8adc_29d4, 0x6a8c_c9d6, 0x2aa6_e8ad, 0x0ab3_f6db];
/// Message posted by the coverage ring callback.
pub const MSG_COVERAGE_RING: u32 = <msg::Msg0a456d96 as MessageId>::ID;
/// Lock/Unlock flags of `DrawPerformanceMeter` (0x8010).
pub const PERFORMANCE_METER_LOCK: u32 = 0x8010;
/// Group id for the `MySim` icons.
pub const MYSIM_ICON_GROUP: u32 = 0x46a0_06b0;

/// The `SetOrGetControlValue` table: entry `id & 0xfff` of a control id names the function that reads or
/// writes that control's value; `None` entries name no function.
pub const CONTROL_VALUE_FUNCTIONS: [Option<ControlValueFn>; 127] = [
    Some(ViewInputControlQuery::set_or_get_name),
    Some(ViewInputControlQuery::set_or_get_fire_station_effectiveness),
    Some(ViewInputControlQuery::set_or_get_fire_station_local_funding),
    Some(ViewInputControlQuery::set_or_get_fire_station_engine_count),
    Some(ViewInputControlQuery::set_or_get_fire_station_maintenance_cost),
    None,
    Some(ViewInputControlQuery::set_or_get_police_station_effectiveness),
    Some(ViewInputControlQuery::set_or_get_police_station_arrest_count),
    Some(ViewInputControlQuery::set_or_get_police_station_crime_count),
    Some(ViewInputControlQuery::set_or_get_police_station_local_funding),
    Some(ViewInputControlQuery::set_or_get_police_station_patrol_car_count),
    Some(ViewInputControlQuery::set_or_get_police_station_maintenance_cost),
    Some(ViewInputControlQuery::set_or_get_jail_condition),
    Some(ViewInputControlQuery::set_or_get_jail_cell_count),
    Some(ViewInputControlQuery::set_or_get_jail_inmate_count),
    Some(ViewInputControlQuery::set_or_get_jail_maintenance_cost),
    Some(ViewInputControlQuery::set_or_get_park_maintenance_cost),
    Some(ViewInputControlQuery::set_or_get_airport_occupant_air_traffic_volume),
    Some(ViewInputControlQuery::set_or_get_airport_occupant_noise_pollution),
    Some(ViewInputControlQuery::set_or_get_airport_occupant_maintenance_cost),
    Some(ViewInputControlQuery::set_or_get_airport_occupant_lost_luggage),
    Some(ViewInputControlQuery::set_or_get_seaport_occupant_sea_traffic_volume),
    Some(ViewInputControlQuery::set_or_get_water_pollution_volume),
    Some(ViewInputControlQuery::set_or_get_school_grade),
    Some(ViewInputControlQuery::set_or_get_school_local_staff_funding),
    Some(ViewInputControlQuery::set_or_get_school_local_bus_funding),
    Some(ViewInputControlQuery::set_or_get_school_teacher_count),
    Some(ViewInputControlQuery::set_or_get_school_desk_count),
    Some(ViewInputControlQuery::set_or_get_school_student_count),
    Some(ViewInputControlQuery::set_or_get_museum_exhibit_tickets_available),
    Some(ViewInputControlQuery::set_or_get_library_books_borrowed_count),
    Some(ViewInputControlQuery::set_or_get_library_books_in_collection_count),
    Some(ViewInputControlQuery::set_or_get_hospital_grade),
    Some(ViewInputControlQuery::set_or_get_hospital_local_staff_funding),
    Some(ViewInputControlQuery::set_or_get_hospital_local_ambulance_funding),
    Some(ViewInputControlQuery::set_or_get_hospital_doctor_count),
    Some(ViewInputControlQuery::set_or_get_hospital_bed_count),
    Some(ViewInputControlQuery::set_or_get_hospital_patient_count),
    None,
    None,
    None,
    Some(ViewInputControlQuery::set_or_get_incinerator_efficiency),
    Some(ViewInputControlQuery::set_or_get_incinerator_percent_capacity),
    Some(ViewInputControlQuery::set_or_get_incinerator_trash_incinerated),
    Some(ViewInputControlQuery::set_or_get_air_pollution_volume),
    Some(ViewInputControlQuery::set_or_get_waste_to_energy_efficiency),
    Some(ViewInputControlQuery::set_or_get_waste_to_energy_percent_capacity),
    Some(ViewInputControlQuery::set_or_get_waste_to_energy_max_power_output_capacity),
    Some(ViewInputControlQuery::set_or_get_waste_to_energy_current_power_output_capacity),
    Some(ViewInputControlQuery::set_or_get_waste_to_energy_power_used),
    Some(ViewInputControlQuery::set_or_get_waste_to_energy_cost_per_unit),
    Some(ViewInputControlQuery::set_or_get_waste_to_energy_trash_incinerated),
    Some(ViewInputControlQuery::set_or_get_power_plant_efficiency),
    Some(ViewInputControlQuery::set_or_get_power_plant_percent_capacity),
    Some(ViewInputControlQuery::set_or_get_power_plant_max_power_output_capacity),
    Some(ViewInputControlQuery::set_or_get_power_plant_current_power_output_capacity),
    Some(ViewInputControlQuery::set_or_get_power_plant_power_used),
    Some(ViewInputControlQuery::set_or_get_power_plant_cost_per_unit),
    Some(ViewInputControlQuery::set_or_get_water_building_efficiency),
    Some(ViewInputControlQuery::set_or_get_water_building_usage_percent),
    Some(ViewInputControlQuery::set_or_get_water_building_max_capacity),
    Some(ViewInputControlQuery::set_or_get_water_building_current_capacity),
    Some(ViewInputControlQuery::set_or_get_water_building_water_used),
    Some(ViewInputControlQuery::set_or_get_water_building_cost_per_unit),
    Some(ViewInputControlQuery::set_or_get_water_building_pump_condition),
    Some(ViewInputControlQuery::set_or_get_transit_station_service_quality),
    Some(ViewInputControlQuery::set_or_get_transit_station_usage_percent),
    Some(ViewInputControlQuery::set_or_get_transit_station_maintenance_cost),
    Some(ViewInputControlQuery::set_or_get_transit_station_actual_usage),
    Some(ViewInputControlQuery::set_or_get_transit_station_max_capacity),
    Some(ViewInputControlQuery::set_or_get_transit_station_global_funding),
    Some(ViewInputControlQuery::set_or_get_landmark_funding),
    None,
    Some(ViewInputControlQuery::set_or_get_landmark_maintenance),
    Some(ViewInputControlQuery::set_or_get_landmark_homage),
    None,
    None,
    None,
    None,
    None,
    None,
    Some(ViewInputControlQuery::set_or_get_rci_building_current_occupancy),
    Some(ViewInputControlQuery::set_or_get_rci_building_max_occupancy),
    Some(ViewInputControlQuery::set_or_get_rci_building_wealth_level),
    Some(ViewInputControlQuery::set_or_get_rci_building_pollution),
    Some(ViewInputControlQuery::set_or_get_rci_building_crime),
    Some(ViewInputControlQuery::set_or_get_rci_building_land_value),
    Some(ViewInputControlQuery::set_or_get_residential_building_commute),
    Some(ViewInputControlQuery::set_or_get_residential_building_mayor_approval),
    Some(ViewInputControlQuery::set_or_get_residential_building_eq),
    Some(ViewInputControlQuery::set_or_get_residential_building_hq),
    Some(ViewInputControlQuery::set_or_get_residential_building_my_simicon),
    Some(ViewInputControlQuery::set_or_get_commercial_service_building_customers),
    None,
    Some(ViewInputControlQuery::set_or_get_recycling_center_efficiency),
    Some(ViewInputControlQuery::set_or_get_recycling_center_percent_capacity),
    Some(ViewInputControlQuery::set_or_get_recycling_center_trash_recycled),
    Some(ViewInputControlQuery::set_or_get_waste_to_energy_percent_condition),
    Some(ViewInputControlQuery::set_or_get_power_plant_percent_condition),
    Some(ViewInputControlQuery::set_or_get_power_plant_local_funding),
    None,
    None,
    None,
    None,
    None,
    None,
    None,
    Some(ViewInputControlQuery::set_or_get_occupant_goofy_stat),
    Some(ViewInputControlQuery::set_or_get_occupant_cost),
    Some(ViewInputControlQuery::set_or_get_water_treatment_plant_efficiency),
    None,
    None,
    None,
    None,
    None,
    Some(ViewInputControlQuery::set_or_get_water_building_percent_condition),
    Some(ViewInputControlQuery::set_or_get_rci_building_traffic),
    Some(ViewInputControlQuery::set_or_get_rci_building_garbage),
    Some(ViewInputControlQuery::set_or_get_occupant_is_powered),
    Some(ViewInputControlQuery::set_or_get_occupant_is_watered),
    Some(ViewInputControlQuery::set_or_get_seaport_occupant_maintenance_cost),
    Some(ViewInputControlQuery::set_or_get_why_occupant_abandoned),
    Some(ViewInputControlQuery::set_or_get_occupant_is_historical),
    Some(ViewInputControlQuery::set_or_get_airport_occupant_usage),
    Some(ViewInputControlQuery::set_or_get_airport_occupant_capacity),
    Some(ViewInputControlQuery::set_or_get_seaport_occupant_usage),
    Some(ViewInputControlQuery::set_or_get_seaport_occupant_capacity),
];

/// Signature of the functionTable's functions: (parent window, id, set, occupant) -> bool.
pub type ControlValueFn = fn(&dyn WinInterface, u32, bool, Option<&Rc<dyn OccupantInterface>>) -> bool;

/// The function a query dialog slider calls back when it moves.
///
/// The slider window keeps it as a small non-zero handle in its function parameter, so the dialog can
/// find the function again without storing a raw code address.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SliderFunction {
    FireStationLocalFunding,
    PoliceStationLocalFunding,
    SchoolLocalStaffFunding,
    SchoolLocalBusFunding,
    HospitalLocalStaffFunding,
    HospitalLocalAmbulanceFunding,
    PowerPlantLocalFunding,
}

impl SliderFunction {
    /// Every slider function, in handle order.
    pub const ALL: [SliderFunction; 7] = [
        SliderFunction::FireStationLocalFunding,
        SliderFunction::PoliceStationLocalFunding,
        SliderFunction::SchoolLocalStaffFunding,
        SliderFunction::SchoolLocalBusFunding,
        SliderFunction::HospitalLocalStaffFunding,
        SliderFunction::HospitalLocalAmbulanceFunding,
        SliderFunction::PowerPlantLocalFunding,
    ];

    /// The value stored in the slider's function parameter. Never zero: zero means "no function".
    pub fn handle(self) -> usize {
        self as usize + 1
    }

    /// The slider function a stored handle names, or `None` for zero and unknown values.
    pub fn from_handle(handle: usize) -> Option<SliderFunction> {
        Self::ALL.get(handle.checked_sub(1)?).copied()
    }

    /// The set-or-get function this value stands for.
    pub fn function(self) -> ControlValueFn {
        match self {
            Self::FireStationLocalFunding => ViewInputControlQuery::set_or_get_fire_station_local_funding,
            Self::PoliceStationLocalFunding => ViewInputControlQuery::set_or_get_police_station_local_funding,
            Self::SchoolLocalStaffFunding => ViewInputControlQuery::set_or_get_school_local_staff_funding,
            Self::SchoolLocalBusFunding => ViewInputControlQuery::set_or_get_school_local_bus_funding,
            Self::HospitalLocalStaffFunding => ViewInputControlQuery::set_or_get_hospital_local_staff_funding,
            Self::HospitalLocalAmbulanceFunding => ViewInputControlQuery::set_or_get_hospital_local_ambulance_funding,
            Self::PowerPlantLocalFunding => ViewInputControlQuery::set_or_get_power_plant_local_funding,
        }
    }
}

/// The function of entry `idx` of the control table, `None` for an empty entry or an index past the end.
pub fn control_value_function(idx: u32) -> Option<ControlValueFn> {
    *CONTROL_VALUE_FUNCTIONS.get(idx as usize)?
}

/// The common test of the `EnumFunc`*Value: bit 12 of the id, parent and occupant non-null, index <= 126 and
/// entry non-null; then the function with `set`.
pub fn call_control_value(
    parent: Option<&dyn WinInterface>,
    id: u32,
    set: bool,
    occ: Option<&Rc<dyn OccupantInterface>>,
) -> bool {
    let idx = id & 0xfff;
    if ((id >> 8).trunc::<u8>() & 0x10) == 0 || idx > 126 {
        return false;
    }
    let (Some(p), Some(_)) = (parent, occ) else { return false };
    match control_value_function(idx) {
        Some(f) => f(p, id, set, occ),
        None => false,
    }
}

use framework::x86::cvttss2si as cvttss2si_07c;

/// Clamps x to the range from 0 to cell width times cell count X, and z to the range from 0 to cell width times cell count Z. The clamp order is kept so that NaN inputs resolve the same way. Returns the terrain altitude at the clamped point.
pub fn safe_get_altitude(t: &dyn TerrainInterface, x: f32, z: f32) -> f32 {
    let w = t.cell_width();
    let max_x = t.cell_count_x().to_f32_lossy() * w;
    let w2 = t.cell_width();
    let max_z = t.cell_count_z().to_f32_lossy() * w2;
    // maxss %xmm1(0), x: 0 > x ? 0 : x (NaN yields x).
    let cx = if 0.0 > x { 0.0 } else { x };
    let cz = if 0.0 > z { 0.0 } else { z };
    let cx = if max_x <= cx { max_x } else { cx };
    let cz = if max_z <= cz { max_z } else { cz };
    t.get_altitude(cx, cz)
}

/// Converts a connection type from 1 to 12 to its commodity type using the table. Any other value gives -1.
pub fn convert_connection_type_to_commodity_type(ty: i32) -> i32 {
    let i = ty.wrapping_sub(1).cast_unsigned();
    if i <= 11 { CONNECTION_COMMODITY_TYPES[i as usize] } else { -1 }
}

impl ViewInputControlQuery {
    /// Always returns false.
    pub fn should_stack(&self) -> bool {
        false
    }

    /// Returns false if the occupant is missing or is not a building occupant. Otherwise writes its name to the string and returns true.
    pub fn get_occupant_name(occ: Option<&Rc<dyn OccupantInterface>>, s: &mut EngineString) -> bool {
        let Some(occ) = occ else { return false };
        let Some(b) = occ.as_building_occupant() else { return false };
        b.get_name(s)
    }

    /// Returns the building wealth for a lot. Looks up the building type. If the type is 0, returns the lot's occupant wealth. Otherwise returns the wealth field of that type's building profile, read by reference rather than copied.
    pub fn get_building_wealth_07c(lot: &dyn LotInterface) -> u32 {
        let t = lot.get_building_type(false);
        if t == 0 {
            return lot.get_occupant_wealth().0;
        }
        let bds = ctx().building_development_sim();
        bds.get_building_profile(t.cast_unsigned()).wealth
    }

    /// Adds up the counts of matching trips into the travel type bits (0 to 8) of the lot's mask. Bit 0 is excluded when the lot's mask has 0x1cc set.
    /// Each non-zero count is written as 'name: count', using the travel type's localized name, joined by newlines. If nothing is written, the localized 'no trips' text is written instead.
    pub fn calculate_trip_volume_from_traffic_paths(lot: Option<&Rc<dyn LotInterface>>, s: &mut EngineString) {
        let Some(lot) = lot else { return };
        let Some(ts) = lot.as_traffic_source() else { return };
        let list = ts.get_trip_data_list();
        let mut counts = [0i32; 9];
        for t in list.borrow().iter() {
            if t.byte_36 & 0xa == 8 {
                let volume_mask = t.version_2_extra;
                let travel_mask =
                    if (volume_mask.trunc::<u16>() & 0x1cc) == 0 { volume_mask } else { volume_mask & 0xffff_fffe };
                for (bit, c) in counts.iter_mut().enumerate() {
                    if (travel_mask >> bit) & 1 != 0 {
                        *c = c.wrapping_add(t.value_30.cast_signed());
                    }
                }
            }
        }
        for (i, &n) in counts.iter().enumerate() {
            if n != 0 {
                if !s.as_str().is_empty() {
                    s.append("\n");
                }
                let name = crate::app_statics::sl_string_load(QUERY_TEXT_GROUP, TRAVEL_TYPE_STRINGS[i], true)
                    .unwrap_or_default();
                s.append(&format!("{name}: {n}"));
            }
        }
        if !s.as_str().is_empty() {
            return;
        }
        set_text(s, &crate::app_statics::sl_string_load(QUERY_TEXT_GROUP, TRIP_VOLUME_NONE, true).unwrap_or_default());
    }

    /// The route that DoesRouteCrossCell/GetRouteTravelTypes read: `vec_18` when `alt` and bit 0 of
    /// `f36` is clear, otherwise `vec_0`.
    fn route_07c(trip: &TripData, alt: bool) -> &[u8] {
        if trip.byte_36 & 1 == 0 && alt { &trip.vec_18 } else { &trip.vec_0 }
    }

    /// Returns true if the trip's destination lies inside the rectangle. Otherwise it walks the route and returns true if any point lies inside it.
    /// If the route flag is 1, only points whose type is not 6 count. If it is 2, only type 6 points count. For any other value, all points count.
    pub fn does_route_cross_cell(&self, trip: &TripData, r: &GridRect<i32>, alt: bool) -> bool {
        use ::av_automata::compressed_route_reader::{CompressedRouteReader, UncompressedData};
        let inside = |x: i32, z: i32| r.x1 <= x && r.y1 <= z && r.x2 >= x && r.y2 >= z;
        if inside(i32::from(trip.short_38), i32::from(trip.short_3a)) {
            return true;
        }
        let mut rd = CompressedRouteReader::default();
        rd.set_data(Self::route_07c(trip, alt));
        let mode = self.route_mode();
        let mut ud = UncompressedData::default();
        while rd.get_next(&mut ud) {
            let ok = match mode {
                1 => ud.flags != 6,
                2 => ud.flags == 6,
                _ => true,
            };
            if ok && inside(i32::from(ud.x), i32::from(ud.z)) {
                return true;
            }
        }
        false
    }

    /// Returns the OR of `1 << type` for each point on the route. The shift amount is taken modulo 32.
    pub fn get_route_travel_types(trip: &TripData, alt: bool) -> u32 {
        use ::av_automata::compressed_route_reader::{CompressedRouteReader, UncompressedData};
        let mut rd = CompressedRouteReader::default();
        rd.set_data(Self::route_07c(trip, alt));
        let mut ud = UncompressedData::default();
        let mut v = 0u32;
        while rd.get_next(&mut ud) {
            v |= 1u32.wrapping_shl(u32::from(ud.flags));
        }
        v
    }

    /// The automaton under screen point (`x`, `y`), picked through an automaton-only occupant
    /// filter. `None` without a renderer or when no automaton is hit.
    pub fn pick_automaton(x: i32, y: i32) -> Option<Rc<dyn AutomatonInterface>> {
        let f: Rc<dyn OccupantFilterInterface> = AutomatonOccupantFilter::default().into_rc();
        Self::pick_owner_07c(x, y, &f, |o| av_iface::handle_occupant(o).and_then(|occ| occ.as_automaton()))
    }

    /// The stoplight prop under screen point (`x`, `y`), picked through a stoplight-only
    /// occupant filter. `None` without a renderer or when no stoplight is hit.
    pub fn pick_stoplight_prop(x: i32, y: i32) -> Option<Rc<dyn PropOccupantInterface>> {
        let f: Rc<dyn OccupantFilterInterface> = StoplightPropOccupantFilter::default().into_rc();
        Self::pick_owner_07c(x, y, &f, |o| av_iface::handle_occupant(o).and_then(|occ| occ.as_prop_occupant()))
    }

    /// Picks a model through filter `f` and converts its owner with `qi`; `None` without a
    /// renderer, without a hit, or when `qi` rejects the owner.
    fn pick_owner_07c<T: ?Sized>(
        x: i32,
        y: i32,
        f: &Rc<dyn OccupantFilterInterface>,
        qi: impl Fn(&Rc<dyn Object>) -> Option<Rc<T>>,
    ) -> Option<Rc<T>> {
        let r = ctx().try_renderer()?.clone();
        let mut model: Option<Rc<dyn ModelInstanceInterface>> = None;
        if !r.pick(x, y, Some(f), &mut model) {
            return None;
        }
        let model = model.expect("a renderer hit always sets the model");
        model.get_owner().and_then(|o| qi(&o))
    }

    /// Left mouse-up handler. Stops the timer, clears the view's cursor text, hides the tip window and resets its state flag. Returns true.
    pub fn on_mouse_up_l(&self, _x: i32, _y: i32, _modifiers: u32) -> bool {
        self.timer.stop();
        self.view3d().clear_cursor_text(QUERY_CURSOR_TEXT);
        let tip = self.tip.borrow().clone().expect("+0x68 cISC4WinCalloutBox (the original does not test)");
        tip.as_igz_win().expect("cISC4WinCalloutBox::AsIGZWin (the original does not test)").hide_window();
        self.mouse_down.set(0);
        true
    }

    /// Posts the coverage ring message to the message system if it is available. Otherwise does nothing.
    pub fn coverage_ring_callback() {
        let Some(ms2) = sl_ms2() else { return };
        ms2.post(&msg::Msg0a456d96 {}, false);
    }

    /// Sets the text of the edit control with the given id, found recursively in the window. The text is set without notification, flag 8 is cleared and flag 0x200 is set. Returns false if there is no window or no such child.
    pub fn set_edit_control_text(win: Option<&dyn WinInterface>, id: u32, text: &str) -> bool {
        let Some(win) = win else { return false };
        let Some(c) = win.get_child_as_recursive(id, IID_IGZ_WIN_TEXT_EDIT) else { return false };
        let e = text_edit_07c(&c);
        e.set_text_string(text, false);
        e.set_flag(8, false);
        e.set_flag(0x200, true);
        true
    }

    /// Reads an edit control's text into the string, and its length into `len`. Returns false if there is no window or no such child.
    pub fn edit_control_text(win: Option<&dyn WinInterface>, id: u32) -> Option<(EngineString, u32)> {
        let c = win?.get_child_as_recursive(id, IID_IGZ_WIN_TEXT_EDIT)?;
        let e = text_edit_07c(&c);
        let len = e.get_text_length();
        let t = e.get_text();
        Some((EngineString::from_str(&String::from_utf8_lossy(&t)), len))
    }

    /// Sets the caption of the fixed child static-text control with the given id. Returns false if there is no window or no such child.
    pub fn set_static_control_text(win: Option<&dyn WinInterface>, id: u32, text: &str) -> bool {
        let Some(win) = win else { return false };
        let Some(c) = win.get_child_as_recursive(id, IID_IGZ_WIN_TEXT) else { return false };
        c.set_caption(text);
        true
    }

    /// Reads the value of the slider child with id `0x21325207` through its `GetValue`.
    pub fn slider_control_value(win: Option<&dyn WinInterface>, id: u32) -> Option<i32> {
        use av_win::controls::slider::WinSliderInterface;
        let c = win?.get_child_as_recursive(id, IID_IGZ_WIN_SLIDER)?;
        let s: &dyn WinSliderInterface =
            av_win::controls::slider::as_slider(&*c).expect("GetChildAsRecursive answered cIGZWinSlider");
        Some(s.get_value())
    }

    /// Draws the performance meter into the window's drawing buffer, locked while drawing and unlocked afterwards.
    /// If the buffer has an image, the image's bottom half fills the whole area, and its top half fills the left part, whose width is the area's width times `frac`, truncated to whole tiles.
    pub fn draw_performance_meter(bmp: &dyn av_win::controls::bmp::WinBMPInterface, frac: f32) {
        let win = bmp.as_igz_win().expect("cIGZWinBMP::AsIGZWin (the original does not test)");
        let dst = win.get_buffer_to_draw_to().expect("GetBufferToDrawTo (the original does not test)");
        let img = bmp.get_bmp(IID_IGZ_BUFFER_07C);
        if !dst.lock(PERFORMANCE_METER_LOCK) {
            return;
        }
        if let Some(img) = img {
            let mut area = dst.get_buffer_area();
            let h = img.height();
            let w = img.width().cast_signed();
            let h2 = img.height();
            let src = av_win::types::Rect {
                left: 0,
                top: (h >> 1).cast_signed(),
                right: w,
                bottom: ((h2 >> 1).cast_signed()).wrapping_add(area.bottom).wrapping_sub(area.top),
            };
            av_win::controls::graph::rzdraw::draw_blt_tiled(&dst, &img, &src, &area, 0, 0, None);
            let l = area.left;
            let v = area.right.wrapping_sub(l).to_f32_lossy() * frac;
            area.right = cvttss2si_07c(v).wrapping_add(l);
            let w = img.width().cast_signed();
            let src = av_win::types::Rect { left: 0, top: 0, right: w, bottom: area.bottom.wrapping_sub(area.top) };
            av_win::controls::graph::rzdraw::draw_blt_tiled(&dst, &img, &src, &area, 0, 0, None);
        }
        dst.unlock(PERFORMANCE_METER_LOCK);
    }

    /// Stores `v` as a float32 in parameter `0xea563ab0` of the bitmap window with the given id, creating the variant if none exists, then sets it back as the parameter.
    pub fn set_performance_meter_value(win: Option<&dyn WinInterface>, id: u32, v: f32) -> bool {
        let Some(win) = win else { return false };
        let Some(c) = win.get_child_as_recursive(id, IID_IGZ_WIN_BMP) else { return false };
        let var = c.get_param(PARAM_PERFORMANCE_METER).unwrap_or_default();
        *var.borrow_mut() = framework::variant::VariantValue::Float32(v);
        c.set_param(PARAM_PERFORMANCE_METER, Some(var));
        true
    }

    /// For a valid connection cell with no city on it, finds the connection of the given type and returns the city at its far end; otherwise null.
    pub fn find_city_on_other_side_of_connection(
        ty: NeighborsSimulator_ConnectionType,
        x: i32,
        z: i32,
    ) -> Option<Rc<dyn RegionalCityInterface>> {
        let ns = ctx().neighbors_sim();
        if !::av_sim::neighbors_simulator::NeighborsSimulator::is_valid_connection_cell(x, z, None) {
            return None;
        }
        ns.find_connection(ty, x, z)?;
        ns.find_city_on_other_side_of_connection(x, z)
    }

    /// The occupant's cell: its position (`get_position`) converted to x and z by the city's
    /// position-to-cell lookup.
    fn occupant_cell_07c(occ: &dyn OccupantInterface) -> (i32, i32) {
        let mut p = [0f32; 3];
        occ.get_position(&mut p);
        let (mut x, mut z) = (0, 0);
        ctx().city().position_to_cell(p[0], p[2], &mut x, &mut z);
        (x, z)
    }

    /// Returns the capacity of the occupant's lot at its cell for the occupant's wealth; 0 if there is no lot.
    /// If that capacity is 0 and the occupant is a building occupant, falls back to the building profile's field 8.
    pub fn get_occupant_capacity(occ: &dyn OccupantInterface) -> u32 {
        let (x, z) = Self::occupant_cell_07c(occ);
        let lm = ctx().lot_manager();
        let Some(lot) = lm.get_lot(x, z, false) else { return 0 };
        let cap = u32::from(lot.get_capacity_by_wealth(lot.get_occupant_wealth()).trunc::<u16>());
        if cap != 0 {
            return cap;
        }
        match occ.as_building_occupant() {
            Some(b) => b.get_building_profile().word_8,
            None => 0,
        }
    }

    /// Returns the land value at the occupant's cell, read from slot 5 of the land value simulator.
    pub fn get_land_value(occ: &dyn OccupantInterface) -> i32 {
        let (x, z) = Self::occupant_cell_07c(occ);
        ctx().land_value_sim().get_land_value_type(x, z)
    }

    /// Returns the average aura (plus 128) over the lot's bounding rectangle, as a percentage of 255, computed as `sum as f32 / n as f32 * 100 / 255`. Without a lot, 0.
    /// An empty rectangle gives 0/0, which yields the NaN bit pattern `0xffc00000`, and this is kept.
    pub fn get_mayor_rating_percent(occ: &dyn OccupantInterface) -> f32 {
        let (x, z) = Self::occupant_cell_07c(occ);
        let lm = ctx().lot_manager();
        let Some(lot) = lm.get_lot(x, z, false) else { return 0.0 };
        let mut r = GridRect::<i32>::default();
        lot.get_bounding_rect(&mut r);
        let (mut sum, mut n) = (0u32, 0u32);
        if r.x1 <= r.x2 {
            let aura = ctx().aura_sim();
            for cx in r.x1..=r.x2 {
                for cz in r.y1..=r.y2 {
                    n = n.wrapping_add(1);
                    sum = sum.wrapping_add(i32::from(aura.get_aura_value(cx, cz)).cast_unsigned()).wrapping_add(128);
                }
            }
        }
        if n == 0 {
            return f32::from_bits(0xffc0_0000);
        }
        sum.to_f32_lossy() / n.to_f32_lossy() * 100.0 / 255.0
    }

    /// Returns the rating-in-3-degrees string from group 0xea5524eb: below 33.3 gives `0x4a5fe266`, [33.3, 66.6) gives `0x0a5fe260`, and anything else, including NaN, gives `0xaa5fe249`.
    pub fn rating_in_3_degrees_from_percent(pct: f32) -> Option<EngineString> {
        let id = rating_in_3_degrees_id(pct);
        crate::app_statics::load_string(QUERY_TEXT_GROUP, id).map(|t| EngineString::from_str(&t))
    }

    /// Only sets the `MySim` simicon; it never gets one. Without an occupant, a building occupant, or a `MySim` living there, hides windows id, id + 0x100 and id + 0x200.
    /// With `MySim`: if the bitmap id is 0, loads the file from the `MySim` directory and bitmap file name in color 8; otherwise builds the buffer from (0, 0x46a006b0, id, 1). The image goes to window id. On success, shows id + 0x100 of the parent and brings id to the front. Always returns true.
    pub fn set_or_get_residential_building_my_simicon(
        win: &dyn WinInterface,
        id: u32,
        set: bool,
        occ: Option<&Rc<dyn OccupantInterface>>,
    ) -> bool {
        use av_win::controls::utils::set_window_visible;
        if !set {
            return true;
        }
        let hide = || {
            set_window_visible(win, id, false, false);
            set_window_visible(win, id.wrapping_add(0x100), false, false);
            set_window_visible(win, id.wrapping_add(0x200), false, false);
        };
        let Some(occ) = occ else {
            hide();
            return true;
        };
        let Some(b) = occ.as_building_occupant() else {
            hide();
            return true;
        };
        let agents =
            ctx().city().get_my_sim_agent_simulator().expect("GetMySimAgentSimulator (the original does not test)");
        let Some(sim) = agents.my_sim_lives_here(Some(&b)) else {
            hide();
            return true;
        };
        let bitmap = sim.get_bitmap_id();
        let buf = if bitmap == 0 {
            let file = sim.get_bitmap_file();
            let mut path = EngineString::new();
            ctx().sc4().get_my_sim_directory(&mut path);
            path.append(file.as_str());
            ::av_lib::sl_buffer::SLBuffer::from_path(&path, 8, false)
        } else {
            ::av_lib::sl_buffer::SLBuffer::from_ids(0, MYSIM_ICON_GROUP, bitmap.cast_unsigned(), 1, false)
        };
        let ok = match win.get_child_as_recursive(id, IID_IGZ_WIN_BMP) {
            Some(c) => {
                win_bmp_07c(&c).set_bmp(
                    buf.buffer
                        .clone()
                        .map(|b| Rc::new(av_win::graphic_bind::GBuf(b)) as Rc<dyn av_win::draw::BufferInterface>),
                );
                true
            }
            None => false,
        };
        drop(buf);
        if ok {
            let parent = win.get_parent_win().expect("GetParentWin (the original does not test)");
            if let Some(c) = parent.get_child_as_recursive(id.wrapping_add(0x100), IID_IGZ_WIN_BMP) {
                c.show_window();
                if let Some(c) = win.get_child_as_recursive(id, IID_IGZ_WIN_BMP) {
                    c.pull_to_front();
                }
            }
        }
        true
    }

    /// Gets or sets whether the occupant's lot is historical. Without a lot, returns false.
    /// On set, the button id receives the lot's historical flag; on get, the flag is set from the button's state.
    pub fn set_or_get_occupant_is_historical(
        win: &dyn WinInterface,
        id: u32,
        set: bool,
        occ: Option<&Rc<dyn OccupantInterface>>,
    ) -> bool {
        let lm = ctx().lot_manager();
        let Some(lot) = lm.get_occupant_lot(occ) else { return false };
        if set {
            av_win::controls::utils::set_button_toggle_state(win, id, lot.is_historical());
        } else {
            lot.set_historical(av_win::controls::utils::get_button_toggle_state(win, id));
        }
        true
    }

    /// Adds the message filter to the child, then recurses into its children.
    pub fn enum_func_set_filter(child: &WinRef, filter: &Rc<dyn av_win::win::WinMessageFilter>) -> bool {
        child.add_message_filter(filter.clone());
        child.enum_children(IID_IGZ_WIN, &mut |_, _, c| Self::enum_func_set_filter(c, filter));
        true
    }

    /// Removes the message filter from the child, clears each of the parameters in `CLEAR_FILTER_PARAMS` that is present (setting it to null and dropping it), and recurses into the children.
    pub fn enum_func_clear_filter(child: &WinRef, filter: &Rc<dyn av_win::win::WinMessageFilter>) -> bool {
        child.remove_message_filter(filter);
        for k in CLEAR_FILTER_PARAMS {
            if child.get_param(k).is_some() {
                child.set_param(k, None);
            }
        }
        child.enum_children(IID_IGZ_WIN, &mut |_, _, c| Self::enum_func_clear_filter(c, filter));
        true
    }

    /// Runs the child's function-table entry for the id in set mode. If it did not handle the call, recurses into the children.
    pub fn enum_func_set_value(
        parent: Option<&dyn WinInterface>,
        id: u32,
        child: &WinRef,
        occ: Option<&Rc<dyn OccupantInterface>>,
    ) -> bool {
        if call_control_value(parent, id, true, occ) {
            return true;
        }
        child.enum_children(IID_IGZ_WIN, &mut |p, i, c| Self::enum_func_set_value(Some(p), i, c, occ));
        true
    }

    /// Skips the text-edit child (0x231a1c57) and the child with id 0x8810. For the others, runs the set-value enumeration, which recurses by itself.
    pub fn enum_func_update_value(
        parent: Option<&dyn WinInterface>,
        id: u32,
        child: &WinRef,
        occ: Option<&Rc<dyn OccupantInterface>>,
    ) -> bool {
        if child.query_interface(IID_IGZ_WIN_TEXT_EDIT) || child.query_interface(IID_UPDATE_VALUE_SKIP) {
            return true;
        }
        if call_control_value(parent, id, true, occ) {
            return true;
        }
        child.enum_children(IID_IGZ_WIN, &mut |p, i, c| Self::enum_func_update_value(Some(p), i, c, occ));
        true
    }

    /// Runs the set-value enumeration in get mode.
    pub fn enum_func_get_value(
        parent: Option<&dyn WinInterface>,
        id: u32,
        child: &WinRef,
        occ: Option<&Rc<dyn OccupantInterface>>,
    ) -> bool {
        if call_control_value(parent, id, false, occ) {
            return true;
        }
        child.enum_children(IID_IGZ_WIN, &mut |p, i, c| Self::enum_func_get_value(Some(p), i, c, occ));
        true
    }

    /// Releases the timer and the owned fields. In Rust this is just the field drops, with no `Drop` impl of its own.
    pub fn drop_d1_07c(&mut self) {}
}

/// The LTEXT id for the rating-in-3-degrees string, chosen by comparing the percentage with 33.3 and 66.6.
pub fn rating_in_3_degrees_id(pct: f32) -> u32 {
    if pct < 33.3f32 {
        0x4a5f_e266
    } else if (33.3f32..66.6f32).contains(&pct) {
        0x0a5f_e260
    } else {
        0xaa5f_e249
    }
}

/// Destroys the 12 network type entries of the static table at exit. The static here has no destructor, so this is empty.
pub fn cxx_global_array_dtor_1002dc7e4() {}

fn text_edit_07c(c: &WinRef) -> &av_win::controls::text_edit::WinTextEdit {
    av_win::controls::text_edit::as_text_edit(&**c).expect("the window answers cIGZWinTextEdit")
}

fn win_bmp_07c(c: &WinRef) -> Rc<dyn av_win::controls::bmp::WinBMPInterface> {
    av_win::controls::bmp::as_bmp(&**c).expect("the window answers cIGZWinBMP")
}

#[cfg(test)]
mod tests_large_city;
#[cfg(test)]
mod tests_mayor_rating_percent;
#[cfg(test)]
mod tests_meters;
#[cfg(test)]
mod tests_routes_and_thresholds;

// =============================================================================================
// Fichas R9-O0-12a/b/c/d.
// =============================================================================================

/// LTEXT group of `GetBuildingOccupantTrafficInfo` and `GetLotHeadlines` (cSLString(0xea5524eb, …)).
const R9_TEXT_GROUP: u32 = QUERY_TEXT_GROUP;
/// Property (u32 array, type 0x8006) listing the building's categories.
pub const PROP_BUILDING_TRAFFIC_CATEGORIES: u32 = 0xaa1d_d396;
/// Variant type "uint32 array" requested by `GetBuildingOccupantTrafficInfo` (`cmp $0x8006`).
pub const VARIANT_TYPE_UINT32_ARRAY: u32 = 0x8006;
/// Legend button read by the 0x1003 branch of `GetBuildingOccupantTrafficInfo` (0xebb0f666).
pub const LEGEND_BUTTON_TRAFFIC_TOGGLE_12A: u32 = LEGEND_BUTTON_TRAFFIC_TOGGLE;
/// Parameters of the query dialog's slider window (SetSliderControlValue/DoWinProcMessage):
/// value in simoleons (Sint64), `SetOrGet` function (`VoidPtr`) and the controls' ids (u32 array).
pub const PARAM_SLIDER_MONEY: u32 = 0x2aa6_e8ad;
pub const PARAM_SLIDER_FUNCTION: u32 = 0x6a8c_c9d6;
pub const PARAM_SLIDER_IDS: u32 = 0x0ab3_f6db;
/// Query dialog messages (the type 3 message's ID): end and slider moved.
pub const MSG_QUERY_DIALOG_END: u64 = 0x2872_59f6;
pub const MSG_QUERY_DIALOG_SLIDER: u64 = 0x8871_13a3;
/// Text used for an unknown building, in lowercase.
pub const UNKNOWN_BUILDING_STRING: &str = "unknown building";
/// Pollution property (sint32 array: air, water) read by the `SetOrGet`*`PollutionVolume`.
pub const PROP_POLLUTION_AT_CENTER: u32 = 0x2781_2851;
/// Property listing the occupant's budget purposes (u32 vector).
pub const PROP_BUDGET_ITEM_PURPOSES: u32 = 0xea54_d285;
/// Budget purpose of landmarks (0xaa59670c) and the traffic department (0xc921ceeb).
pub const BUDGET_PURPOSE_LANDMARK: u32 = 0xaa59_670c;
pub const BUDGET_DEPARTMENT_TRANSIT: u32 = 0xc921_ceeb;
/// Jail cell factor, 0.8f32, used when setting or getting the jail cell count.
pub const JAIL_CELL_FACTOR: f32 = 0.8;
/// Property (u32) that makes `GetLotHeadlines` put the headline 0x0a5bba2a with priority 90.
pub const PROP_LOT_HEADLINE_90: u32 = 0x8999_b20b;

/// The multimap<int, EngineString> of `GetLotHeadlines`: ascending key and, for the same key, the insertion
/// order (the `__insert_node_at` at the upper bound of libc++).
pub type LotHeadlines = std::collections::BTreeMap<i32, Vec<EngineString>>;

fn headline_insert(m: &mut LotHeadlines, key: i32, text_id: u32) {
    m.entry(key).or_default().push(EngineString::from_str(&sl_text_09b(R9_TEXT_GROUP, text_id)));
}

use framework::cast::*;
use framework::x86::cvttsd2si64 as cvtt_f64_i64_12;

/// The WinSliderInterface of a child window (the port has no subobject: it downcasts to the two classes
/// that answer 0x21325207, as `GetSliderControlValue` does).
fn with_slider_12<R>(
    c: &av_win::win::WinRef,
    f: impl FnOnce(&dyn av_win::controls::slider::WinSliderInterface) -> R,
) -> R {
    f(av_win::controls::slider::as_slider(&**c).expect("the window answers cIGZWinSlider (0x21325207)"))
}

/// The signed 32-bit values of the value (`get_property_value`) of property `id` of the
/// occupant; `None` without the property. At least one value comes back: an empty array reads as one 0.
fn occupant_sint32_property_12(occ: &dyn OccupantInterface, id: u32) -> Option<Vec<i32>> {
    let h = occ.as_property_holder().expect("AsPropertyHolder (the original does not test)");
    let p = h.get_property(id)?;
    let v = p.get_property_value_mut();
    let mut values = v.sint32_values();
    if values.is_empty() {
        values.push(0);
    }
    Some(values)
}

/// Reads the property's value as a list of unsigned 32-bit ints, from the holder.
/// The unsigned 32-bit values and the count of the property's value.
fn property_u32_vec_12(h: Option<&Rc<dyn PropertyHolderInterface>>, id: u32) -> Option<Vec<u32>> {
    let p = h?.get_property(id)?;
    let v = p.get_property_value();
    let n = v.get_count() as usize;
    if n == 0 {
        return Some(Vec::new());
    }
    assert!(!v.ref_uint32().is_null(), "RefUint32 null with count");
    Some(v.uint32_values())
}

impl ViewInputControlQuery {
    /// Gets the traffic title, info text and mode for a building occupant. It uses the occupant's lot and reads the categories property `0xaa1dd396` as a u32 variant.
    /// The lot can change through travel designation. If it does, the designation flag is set to 1 and the lot's rectangle is used.
    /// For the first category found, in a fixed order, sets the title (LTEXT), the `mode` and the trip volume. The volume is computed for the lot in category 0x1000 and for the rectangle in the others. Category 0x1003 sets the flag to 3 and uses button 0xebb0f666 of the legend.
    pub fn get_building_occupant_traffic_info(
        &self,
        title: &mut EngineString,
        info: &mut EngineString,
        mode: &mut u32,
    ) {
        let occ = self.occupant();
        let h = occ.as_property_holder();
        let lm = ctx().lot_manager();
        let Some(mut lot) = lm.get_occupant_lot(Some(&occ)) else { return };
        let h = h.expect("AsPropertyHolder (the original does not test)");
        let Some(prop) = h.get_property(PROP_BUILDING_TRAFFIC_CATEGORIES) else { return };
        let var = prop.get_property_value();
        if var.get_type() != VARIANT_TYPE_UINT32_ARRAY {
            return;
        }
        let ids: Vec<u32> = var.uint32_values();
        if lot.get_travel_designate().is_some() {
            lot = lot.get_travel_designate().expect("GetTravelDesignate");
        }
        self.put_route_mode(1);
        let mut rect = GridRect::<i32>::default();
        lot.get_bounding_rect(&mut rect);
        if ids.is_empty() {
            return;
        }
        let has = |v: u32| ids.contains(&v);
        let load = |t: &mut EngineString, id: u32| set_text(t, &sl_text_09b(R9_TEXT_GROUP, id));
        if has(0x1000) {
            load(title, 0x0baa_b7ff);
            *mode = 0x1441_6208;
            Self::calculate_trip_volume_from_traffic_paths(Some(&lot), info);
            return;
        }
        for (cat, t, m) in
            [(0x1001, 0x4baa_b823, 0x1441_6202), (0x1002, 0x0baa_b82d, 0x1441_6206), (0x1004, 0x4baa_b823, 0x1441_620a)]
        {
            if has(cat) {
                load(title, t);
                *mode = m;
                self.calculate_trip_volume_from_traffic_paths_rect(&rect, info, false);
                return;
            }
        }
        if has(0x1005) {
            *mode = if has(0x1500) {
                0x1441_6207
            } else if has(0x1502) {
                0x1441_6203
            } else if [0x1503, 0x1504, 0x1505, 0x1506, 0x1507].into_iter().any(has) {
                0x1441_6201
            } else if has(0x150a) || has(0x150b) {
                0x1441_620c
            } else if has(0x1006) {
                0x1441_6204
            } else {
                0x1441_6200
            };
            load(title, 0x4baa_b823);
            self.calculate_trip_volume_from_traffic_paths_rect(&rect, info, false);
            return;
        }
        if has(0x1003) {
            self.put_route_mode(3);
            *mode = 0x1441_6209;
            let legend = self.legend.borrow().clone().expect("+0x70 legend (the original does not test)");
            let toggle =
                av_win::controls::utils::get_button_toggle_state(legend.as_win(), LEGEND_BUTTON_TRAFFIC_TOGGLE_12A);
            if [0x1301, 0x1302, 0x1303, 0x1307, 0x1304].into_iter().any(has) {
                load(title, 0xabaa_b83b);
                self.calculate_trip_volume_from_traffic_paths_rect(&rect, info, toggle);
                return;
            }
            if has(0x1300) {
                load(title, 0xcbaa_b854);
                self.calculate_trip_volume_from_traffic_paths_rect(&rect, info, toggle);
                return;
            }
            self.calculate_trip_volume_from_traffic_paths_rect(&rect, info, toggle);
            if info.as_str().is_empty() {
                return;
            }
            load(title, 0x4baa_b823);
            *mode = 0x1441_6209;
            return;
        }
        if has(0x150a) || has(0x150b) {
            self.calculate_trip_volume_from_traffic_paths_rect(&rect, info, false);
            if info.as_str().is_empty() {
                return;
            }
            load(title, 0x4baa_b823);
            *mode = 0x1441_620c;
        }
    }
}

/// Hooks for the non-virtual calls made by the tip-info routine. Each default body is this port's implementation, and tests can override any one of them.
pub trait TipInfoHooks {
    /// Returns whether debug querying is enabled.
    fn is_debug_query_enabled(&self) -> bool {
        is_debug_query_enabled()
    }
    /// Writes the occupant's name into `s`.
    fn occupant_name(&self, occ: &Rc<dyn OccupantInterface>, s: &mut EngineString) -> bool {
        ViewInputControlQuery::get_occupant_name(Some(occ), s)
    }
    /// Returns the building wealth of the lot.
    fn building_wealth(&self, lot: &Rc<dyn LotInterface>) -> u32 {
        ViewInputControlQuery::get_building_wealth(&**lot)
    }
    /// Returns the localized string for the given group and instance.
    fn sl_string(&self, group: u32, instance: u32) -> String {
        crate::app_statics::sl_string_load(group, instance, true).unwrap_or_default()
    }
    /// Writes the description of the building into `s`.
    fn describe_building(&self, occ: &Rc<dyn OccupantInterface>, s: &mut EngineString) {
        describe_building(occ, s);
    }
    /// Writes the population description for the cell at x, z into `s`.
    fn describe_population(&self, x: i32, z: i32, s: &mut EngineString) {
        ViewInputControlQuery::describe_population(x, z, s);
    }
    /// Writes the demand description for the cell at x, z into `s`.
    fn describe_demand(&self, x: i32, z: i32, s: &mut EngineString) {
        describe_demand(x, z, s);
    }
    /// Writes the description of the cell in the given zone type, at `pos`, into `s`.
    fn describe_cell(&self, zone: u32, pos: &[f32; 3], s: &mut EngineString) {
        describe_cell(zone, pos, s);
    }
    /// Writes the headlines for the building occupant into `s`.
    fn building_occupant_headlines(&self, occ: &Rc<dyn OccupantInterface>, s: &mut EngineString) {
        ViewInputControlQuery::get_building_occupant_headlines_text(occ, s);
    }
}

/// The real calls of `GetBuildingOccupantTipInfo`.
pub struct TipInfoCalls;
impl TipInfoHooks for TipInfoCalls {}

/// LTEXT group of the tip (0xea5524eb, the same as the query).
const TIP_TEXT_GROUP_08: u32 = QUERY_TEXT_GROUP;
/// Base id for the tip icons, `0x14416200`; each icon is this base plus an index.
pub const TIP_ICON_BASE_08: u32 = 0x1441_6200;

/// Picks the tip text LTEXT from the developer type of an R (0x1000), C (0x1001) or I (0x1002) building.
/// R and C compare the type directly. I uses a jump table indexed by `(type - 0x4100)` rotated into the low byte, giving 0..3 for 0x4100, 0x4200, 0x4300 and 0x4400.
pub fn tip_developer_text_08(category: u32, dev_type: u32) -> Option<u32> {
    match category {
        0x1000 => match dev_type {
            0x1010 => Some(0xca95_f27e),
            0x1020 => Some(0x6a95_f2b0),
            0x1030 => Some(0xca95_f2b8),
            _ => None,
        },
        0x1001 => match dev_type {
            0x3110 => Some(0x8a95_f2bf),
            0x3120 => Some(0xaa95_f2dc),
            0x3130 => Some(0x8a95_f2e4),
            0x3320 => Some(0x0a95_f39a),
            0x3330 => Some(0x6a95_f3b3),
            _ => None,
        },
        _ => match dev_type.wrapping_sub(0x4100).rotate_left(24) {
            0 => Some(0x4a95_f2eb),
            1 => Some(0x2a95_f324),
            2 => Some(0x6a95_f313),
            3 => Some(0xca95_f31c),
            _ => None,
        },
    }
}

impl ViewInputControlQuery {
    /// Returns the title, text, icon, meter and level of a building's tip through the out parameters. See [`Self::get_building_occupant_tip_info_with`].
    pub fn get_building_occupant_tip_info(
        &self,
        title: &mut EngineString,
        info: &mut EngineString,
        icon: &mut u32,
        meter: &mut u32,
        level: &mut f32,
    ) {
        self.get_building_occupant_tip_info_with(title, info, icon, meter, level, &TipInfoCalls);
    }

    /// Reads the occupant's property holder and its lot from the lot manager.
    /// When debugging is enabled: icon 0, title from property 0x20, the building description and, if there is a lot, the population, demand and cell descriptions at its centre (zone from the zone manager). No headlines.
    /// Otherwise: the title is the occupant's name. The categories property (`0xaa1dd396`, type 0x8006) is read as a variant, and the first category found in the order 0x1000, 0x1001, 0x1002, 0x1003, 0x1004, 0x1501, 0x1500, 0x1502, 0x1503..0x1507, 0x150a, 0x150b, 0x1006 sets the icon, meter, level and text. With no category, the icon is `0x14416200`.
    /// The variant is released, and the headlines go into the text. The title is set once, from the name.
    pub fn get_building_occupant_tip_info_with(
        &self,
        title: &mut EngineString,
        info: &mut EngineString,
        icon: &mut u32,
        meter: &mut u32,
        level: &mut f32,
        h: &dyn TipInfoHooks,
    ) {
        let occ = self.occupant();
        let holder = occ.as_property_holder();
        let lot = ctx().lot_manager().get_occupant_lot(Some(&occ));
        let mut name = EngineString::from_str("");
        if h.is_debug_query_enabled() {
            *icon = 0;
            get_property_string(
                &**holder.as_ref().expect("AsPropertyHolder (the original does not test)"),
                0x20,
                title,
            );
            h.describe_building(&occ, info);
            if let Some(lot) = lot {
                let mut c = [0f32; 3];
                lot.get_center(&mut c);
                let (mut x, mut z) = (0, 0);
                ctx().city().position_to_cell(c[0], c[2], &mut x, &mut z);
                h.describe_population(x, z, info);
                h.describe_demand(x, z, info);
                let zone = ctx().zone_manager().get_zone_type(x, z);
                h.describe_cell(zone.cast_unsigned(), &c, info);
            }
            return;
        }
        h.occupant_name(&occ, &mut name);
        *title = EngineString::from_str(name.as_str());
        let holder = holder.expect("AsPropertyHolder (the original does not test)");
        if let Some(var) = holder.get_property(PROP_BUILDING_TRAFFIC_CATEGORIES).map(|p| p.get_property_value()) {
            if var.get_type() == VARIANT_TYPE_UINT32_ARRAY {
                let ids: Vec<u32> = var.uint32_values();
                self.tip_info_categories_08(&occ, lot.as_ref(), &ids, info, icon, meter, level, h);
            }
            // The variant's release is the Rc's drop.
            drop(var);
        }
        h.building_occupant_headlines(&occ, info);
    }

    /// The tip categories, in the order they are checked.
    #[allow(clippy::too_many_arguments)]
    fn tip_info_categories_08(
        &self,
        occ: &Rc<dyn OccupantInterface>,
        lot: Option<&Rc<dyn LotInterface>>,
        ids: &[u32],
        info: &mut EngineString,
        icon: &mut u32,
        meter: &mut u32,
        level: &mut f32,
        h: &dyn TipInfoHooks,
    ) {
        let has = |v: u32| ids.contains(&v);
        let o = Some(occ);
        if ids.is_empty() {
            *icon = TIP_ICON_BASE_08;
            return;
        }
        // R/C/I buildings: the developer type text (profile of the building type and wealth).
        for (cat, ic) in [(0x1000u32, 0x1441_6208u32), (0x1001, 0x1441_6202), (0x1002, 0x1441_6206)] {
            if !has(cat) {
                continue;
            }
            *icon = ic;
            let Some(lot) = lot else { return };
            let bds = ctx().building_development_sim();
            let ty = lot.get_building_type(false);
            let purpose = bds.get_building_profile(ty.cast_unsigned()).purpose;
            let wealth = h.building_wealth(lot);
            let dt = bds.get_developer_type(BuildingOccupant_PurposeType(purpose), BuildingOccupant_WealthType(wealth));
            if let Some(t) = tip_developer_text_08(cat, dt.0) {
                set_text(info, &h.sl_string(TIP_TEXT_GROUP_08, t));
            }
            return;
        }
        // Transport: airport/seaport (use), otherwise the GetTransitSwitchQueryData of the occupant's cell.
        if has(0x1003) {
            if has(0x1508) || has(0x1509) {
                let air = has(0x1508);
                *meter = if air { 0x1441_6214 } else { 0x1441_6215 };
                if let Some(lot) = lot {
                    let city = ctx().city();
                    let (mut used, mut cap) = (0u32, 0u32);
                    let ok = if air {
                        let dev =
                            city.get_airport_developer().expect("GetAirportDeveloper (the original does not test)");
                        dev.get_airport_usage_values(Some(lot), &mut used, &mut cap)
                    } else {
                        let dev =
                            city.get_seaport_developer().expect("GetSeaportDeveloper (the original does not test)");
                        dev.get_seaport_usage_values(Some(lot), &mut used, &mut cap)
                    };
                    if ok {
                        *level = usage_meter_value(used, cap);
                    }
                }
            } else {
                let mut pos = [0f32; 3];
                occ.get_position(&mut pos);
                let (mut cx, mut cz) = (0, 0);
                ctx().city().position_to_cell(pos[0], pos[2], &mut cx, &mut cz);
                *level = 0.0;
                let mut q = TrafficSimulator_TransitSwitchQueryData::default();
                let ok =
                    ctx().traffic_sim().get_transit_switch_query_data(cx.cast_unsigned(), cz.cast_unsigned(), &mut q);
                *level = transit_meter_value(ok, q.int_0.cast_unsigned(), q.int_c.cast_unsigned());
                let m = if has(0x1307) {
                    Some(0x1441_621c)
                } else if has(0x1300) {
                    Some(0x1441_621b)
                } else if has(0x1301) {
                    Some(0x1441_621a)
                } else if has(0x1302) || has(0x1303) {
                    Some(0x1441_621c)
                } else if has(0x1304) {
                    Some(0x1441_6215)
                } else if has(0x130b) {
                    Some(0x1441_620f)
                } else {
                    None
                };
                if let Some(m) = m {
                    *meter = m;
                }
            }
            *icon = 0x1441_6209;
            return;
        }
        // Utilities: power, water, recycling.
        if has(0x1004) {
            *icon = 0x1441_620a;
            if has(0x1400) {
                *level = ctx().power_sim().get_current_plant_efficiency_percent(o);
                *meter = 0x1441_6218;
            } else if has(0x1401) {
                *meter = 0x1441_6219;
                let (mut e, mut b) = (Percentage::default(), false);
                ctx().plumbing_sim().get_water_producer_info(o, None, None, Some(&mut e), Some(&mut b), None);
                *level = percentage_f32_09b(e);
                if b {
                    set_text(info, &h.sl_string(TIP_TEXT_GROUP_08, 0x4a5f_b66a));
                }
            } else if has(0x1402) {
                *meter = 0x1441_6217;
                let ps = ctx().pollution_sim();
                let (mut max, mut cur) = (Percentage::default(), Percentage::default());
                ps.get_recycling_center_max_capacity(o, &mut max);
                ps.get_recycling_center_current_capacity(o, &mut cur);
                *level = 0.0;
                *level = recycling_meter_value(percentage_f32_09b(cur), percentage_f32_09b(max));
            }
            return;
        }
        // Police (jail, station) and fire.
        if has(0x1501) {
            *icon = 0x1441_6207;
            *meter = 0x1441_6212;
            let ps = ctx().police_sim();
            let pct = ps.get_jailed_percentage();
            let cap = ps.get_jail_capacity_for_occupant(o).cast_unsigned();
            *level = jail_meter_value(pct, cap);
            return;
        }
        if has(0x1500) {
            *icon = 0x1441_6207;
            *meter = 0x1441_6212;
            *level = ctx().police_sim().get_station_efficiency(o);
            return;
        }
        if has(0x1502) {
            *icon = 0x1441_6203;
            *meter = 0x1441_6211;
            *level = ctx().fire_protection_sim().get_station_efficiency(o);
            return;
        }
        // School (0x1503..0x1506) and hospital (0x1507): the related field of the tQueryData.
        if [0x1503, 0x1504, 0x1505, 0x1506, 0x1507].into_iter().any(has) {
            let hospital = !(0x1503..=0x1506).any(has);
            *icon = 0x1441_6201;
            *meter = if hospital { 0x1441_6216 } else { 0x1441_6210 };
            let mut q = empty_query_09b();
            let rs = ctx().residential_sim();
            let ok = if hospital { rs.get_hospital_query_data(o, &mut q) } else { rs.get_school_query_data(o, &mut q) };
            if ok {
                *level = q.float_property_3c;
            }
            return;
        }
        if has(0x150a) || has(0x150b) {
            *icon = 0x1441_620c;
            return;
        }
        *icon = if has(0x1006) { 0x1441_6204 } else { TIP_ICON_BASE_08 };
    }
}

#[cfg(test)]
mod tests_tip_info;

/// Name of the candidate type in `WriteBuildInfo` (switch on the kind; the others, nothing).
fn candidate_kind_name_12(kind: i32) -> Option<&'static str> {
    match kind {
        1 => Some("Refurbish"),
        2 => Some("Build new"),
        3 => Some("Aggregate"),
        4 => Some("Subdivide"),
        _ => None,
    }
}

/// Writes the build log for a growth attempt record: the date, developer type, the record's fields, the outcome stats and, for each construction attempt, the lot sizes, the candidates (the tenth ends the list with "..."), the chosen building and the result.
/// The record has no developer reference here, so the caller passes the developer. The score is written as its truncated integer value.
pub fn write_build_info(
    rec: Option<&::av_sim::tract_developer::GrowthAttempt>,
    developer: Option<&Rc<dyn GrowthDeveloperInterface>>,
) {
    let Some(rec) = rec else { return };
    let bds = ctx().try_building_development_sim();
    let date = date_string_09a(rec.word_0.trunc::<u32>(), 0);
    query_debug_output(&format!("|   Sim date {}\n", date.as_str()));
    query_debug_output("|   Developer type ");
    let ty = developer.expect("+0x10 developer (the original does not test)").get_sub_type();
    let n = developer_short_name(ty.cast_unsigned());
    if !n.is_empty() {
        query_debug_output(n);
    }
    query_debug_output("\n");
    let f = |off: usize| rec.attempt_words_0c[(off - 0xc) / 4].cast_signed();
    query_debug_output(&format!("|   Tract ({}, {})\n", f(0x18), f(0x1c)));
    query_debug_output(&format!("|   Population:             {}\n", f(0x20)));
    query_debug_output(&format!("|   Existing capacity:      {}\n", f(0x28)));
    query_debug_output(&format!("|   Maximum capacity:       {}\n", f(0x2c)));
    query_debug_output(&format!("|   Desirability:           {}\n", f(0x30)));
    query_debug_output(&format!("|   Construction Resources: {}\n", f(0x38)));
    write_outcome_stats(rec);
    for b in &rec.build_attempts {
        query_debug_output("|   \n");
        query_debug_output(&format!("|   Build attempt ({}):\n", if b.is_retry == 0 { "fussy" } else { "not fussy" }));
        query_debug_output("|     Lot sizes:");
        for c in &b.configurations {
            let (mut x, mut z) = (0u32, 0u32);
            c.0.get_size(&mut x, &mut z);
            query_debug_output(&format!(" {}x{}", x.cast_signed(), z.cast_signed()));
        }
        query_debug_output("\n");
        query_debug_output("|     Candidates (in order of preference):\n");
        for (i, cand) in b.candidates.iter().enumerate() {
            let c = cand.borrow();
            query_debug_output("|       ");
            if let Some(k) = candidate_kind_name_12(c.kind) {
                query_debug_output(k);
            }
            query_debug_output(&format!(
                " ({}, {}) {}x{}, existing capacity {} (+ {} abandoned), score:{}\n",
                c.x,
                c.z,
                c.size_x,
                c.size_z,
                c.capacity,
                c.state4_capacity,
                cvttss2si_07c(c.score)
            ));
            if i > 8 {
                // `v7->f38 != v14`: the iterator still points at the current candidate, always different from the end.
                query_debug_output("|       ...\n");
                break;
            }
        }
        let bid = b.state_words_38[2];
        let (name, cap) = if bid == 0 {
            (EngineString::from_str(UNKNOWN_BUILDING_STRING), 0)
        } else {
            let s = bds.as_ref().expect("SL::spBuildingDevelopmentSim (the original does not test)");
            let name = s.get_building_name(bid);
            (name, s.get_building_profile(bid).word_8.cast_signed())
        };
        query_debug_output(&format!(
            "|     Want building capacity [{}, {}]. Selected {} (capacity {})\n",
            b.state_words_38[4].cast_signed(),
            b.state_words_38[5].cast_signed(),
            name.as_str(),
            cap
        ));
        let mut o = EngineString::new();
        outcome_string(b.state_words_38[6].cast_signed(), &mut o);
        query_debug_output(&format!("|     Outcome: {}\n", o.as_str()));
    }
}

impl ViewInputControlQuery {
    /// Collects the headlines for a lot into `out`. Without a developer, nothing is added. Headlines (texts from group 0xea5524eb) are keyed as follows: 90 (property `0x8999b20b`), 100 (needs power and has none), the grade from the subjective value (never reset), and 0/1 for the lot's state and wealth.
    /// Traffic and travel apply only to zones 1..3, 4..6 and 7..9, each with its own texts.
    pub fn get_lot_headlines(lot: &Rc<dyn LotInterface>, out: &mut LotHeadlines) {
        let mut needs = lot.get_needs_power();
        let mut c = [0f32; 3];
        lot.get_center(&mut c);
        let (mut x, mut z) = (0i32, 0i32);
        ctx().city().position_to_cell(c[0], c[2], &mut x, &mut z);
        let bt = lot.get_building_type(false);
        let dev = Self::find_best_developer(&**lot);
        let zone = ctx().zone_manager().get_zone_type(x, z).cast_unsigned();
        let Some(dev) = dev else { return };
        let wealth: i32 = if bt == 0 {
            needs = true;
            0
        } else {
            Self::get_building_wealth(&**lot).cast_signed()
        };
        let h = lot.as_property_holder();
        if prop_u32_07b_opt(h.as_ref(), PROP_LOT_HEADLINE_90).is_some_and(|v| v != 0) {
            headline_insert(out, 90, 0x0a5b_ba2a);
        }
        if needs && !lot.get_has_power() {
            headline_insert(out, 100, 0x6a5b_bba0);
        }
        let d_rc = concrete_developer(&dev);
        let d = &*d_rc;
        // l144.f48: the common output of the GetSubjective*, key of their headlines.
        let mut r = 0i32;
        if get_subjective_pollution(d, x, z, &mut r) == 2 {
            headline_insert(out, r, 0x8a5b_bbf1);
        }
        if get_subjective_garbage(d, x, z, &mut r) == 2 {
            headline_insert(out, r, 0x0a82_439f);
        }
        let pick = |out: &mut LotHeadlines, s: i32, r: i32, bad: u32, good: u32| match s {
            2 => headline_insert(out, r, bad),
            0 => headline_insert(out, r, good),
            _ => {}
        };
        let s = get_subjective_school_grade(d, x, z, &mut r);
        pick(out, s, r, 0x2a5b_bc39, 0xca5b_bc43);
        let s = get_subjective_hospital_grade(d, x, z, &mut r);
        pick(out, s, r, 0x6a5b_bc57, 0x2a5b_bc4d);
        let s = get_subjective_crime_level(d, x, z, &mut r);
        pick(out, s, r, 0x6a5b_bc73, 0x4a5b_bc61);
        if zone <= 9 {
            if (14u32 >> zone) & 1 != 0 {
                let s = get_subjective_traffic_level(d, x, z, &mut r);
                pick(out, s, r, 0x6a5b_bc80, 0x2a5b_bc91);
                match get_subjective_trip_length(d, x, z, &mut r) {
                    2 => headline_insert(out, r, 0xaa5b_bc97),
                    0 => {
                        if lot.get_vacate_reason().0.cast_unsigned() == 4 {
                            headline_insert(out, r, 0xaa5b_bc97);
                        } else {
                            headline_insert(out, r, 0xaa5b_bc9f);
                        }
                    }
                    _ => {}
                }
            } else if (112u32 >> zone) & 1 != 0 {
                let s = get_subjective_traffic_level(d, x, z, &mut r);
                pick(out, s, r, 0x0aa8_7852, 0x6aa8_7825);
                let s = get_subjective_trip_length(d, x, z, &mut r);
                pick(out, s, r, 0x2aa8_786b, 0xcaa8_785c);
            } else if (896u32 >> zone) & 1 != 0 {
                let s = get_subjective_traffic_level(d, x, z, &mut r);
                pick(out, s, r, 0x6a5b_bc80, 0x2a5b_bc91);
                let s = get_subjective_trip_length(d, x, z, &mut r);
                pick(out, s, r, 0x2aa8_786b, 0xcaa8_785c);
            }
        }
        match lot.get_state().0 {
            2 => headline_insert(out, 0, 0x4a5f_bdc4),
            4 => headline_insert(out, 0, 0x0a5f_bdf2),
            _ => {}
        }
        if (lot.get_occupant_wealth().0.cast_signed()) >= wealth {
            return;
        }
        headline_insert(out, 1, 0x6a5f_bed8);
    }
}

// =============================================================================================
// Ficha R-O0-21a.
// =============================================================================================

/// The path view with the 3D view object face the renderer receives. The member is an
/// `Rc<QueryPathView>`; the same `Rc` goes to `AddViewObject` and to `RemoveViewObject`.
pub struct QueryPathView {
    /// The rest of PathView (av_networks).
    pub pv: RefCell<::av_networks::path_view::PathView>,
}

impl QueryPathView {
    /// Creates a new path view.
    pub fn new() -> Rc<QueryPathView> {
        Rc::new(QueryPathView { pv: RefCell::new(::av_networks::path_view::PathView::new()) })
    }

    // The trait method's signature returns an `Option`.
    #[allow(clippy::unnecessary_wraps, reason = "the remove and add calls take an Option of the view object")]
    fn as_view_object(self: &Rc<Self>) -> Option<Rc<dyn ViewObject3DInterface>> {
        Some(self.clone() as Rc<dyn ViewObject3DInterface>)
    }
}

impl Object for QueryPathView {
    // Interface query on the base object: only the generic unknown interface (id 1) is answered, with AddRef (the legacy `query_interface`).
    framework::interfaces! { QueryPathView {
        dyn Object,
    } }
}

impl ViewObject3DInterface for QueryPathView {
    /// Updates the path view over the context's [`::av_networks::path_view::PathDrawContext`] view.
    fn update(&self, draw_context: &DrawContext) -> bool {
        use ::av_networks::path_view::DrawContextRef;
        self.pv.borrow().update(&mut DrawContextRef(draw_context))
    }
    /// The base object does not support picking: ignores the arguments and returns 0.
    fn pick(&self, _a0: &Vector3, _a1: &Vector3, _a2: Option<&DrawContext>, _a3: Option<&mut [f32; 3]>) -> bool {
        false
    }
}

/// The path view (a [`QueryPathView`]).
pub fn query_path_view(pv: &Rc<QueryPathView>) -> &RefCell<::av_networks::path_view::PathView> {
    &pv.pv
}

/// Removes the path view from the renderer and shuts it down. This is the step shared by shutdown and occupant path lookup. The renderer is not null-checked.
fn remove_path_view(pv: &Rc<QueryPathView>) {
    let r = ctx().renderer();
    let r = r.clone();
    let q = pv;
    r.remove_view_object(q.as_view_object().as_ref());
    q.pv.borrow_mut().shutdown();
}

/// Joins the headlines from back to front (greater key first; with the same key, the last inserted first), at most 3 headlines. Before each one, a newline is added if the output is not yet empty (including any text it already had).
pub fn join_building_headlines(m: &LotHeadlines, s: &mut EngineString) {
    for t in m.iter().rev().flat_map(|(_, v)| v.iter().rev()).take(3) {
        if !s.as_str().is_empty() {
            s.append("\n");
        }
        s.append(t.as_str());
    }
}

/// Path thickness per zoom level (0..5). It is indexed by zoom without a bounds check.
pub const ROUTE_THICKNESS_BY_ZOOM: [f32; 6] = [2.0, 2.0, 2.0, 2.0, 1.4, 1.2];

/// One entry per route point type: color, alpha base (`powf(1 - k, trips + 1)`), height above the ground and the `NewPath` order, network flags checked by `HasAnyNetworkFlag`, and the path type passed to `GetBestPath`.
/// #[derive(Clone, Copy, Debug)]
#[derive(Clone, Copy, Debug)]
pub struct TravelTypeAttrs {
    pub color: u32,
    pub alpha_base: f32,
    pub height: f32,
    pub network_flags: u32,
    pub path_type: u32,
}

/// The attributes of travel type `index`, with the network flags of the `travel_type_network_flags` rule. Panics
/// past the table, like indexing it.
pub fn travel_type_attrs(index: usize) -> TravelTypeAttrs {
    let mut at = TRAVEL_TYPE_ATTRS[index];
    // The `travel_type_network_flags` rule replaces the networks of the travel types it names.
    if let Ok(travel_type) = u8::try_from(index) {
        at.network_flags = framework::extension::rules::with_current(|rules| {
            rules.travel_type_networks(travel_type, at.network_flags)
        });
    }
    at
}

/// The attributes of the nine travel types. The thickness table is [`ROUTE_THICKNESS_BY_ZOOM`].
pub const TRAVEL_TYPE_ATTRS: [TravelTypeAttrs; 9] = [
    TravelTypeAttrs { color: 0xffff_00d2, alpha_base: 0.25, height: 0.0, network_flags: 7245, path_type: 2 },
    TravelTypeAttrs { color: 0xff0c_d21a, alpha_base: 0.25, height: 3.0, network_flags: 7245, path_type: 1 },
    TravelTypeAttrs { color: 0xff23_2bd8, alpha_base: 0.25, height: 6.0, network_flags: 7245, path_type: 1 },
    TravelTypeAttrs { color: 0xfff6_821a, alpha_base: 0.25, height: 6.0, network_flags: 258, path_type: 3 },
    TravelTypeAttrs { color: 0xff1e_f5f0, alpha_base: 0.25, height: 0.0, network_flags: 7245, path_type: 1 },
    TravelTypeAttrs { color: 0xff23_3366, alpha_base: 0.25, height: 3.0, network_flags: 258, path_type: 3 },
    TravelTypeAttrs { color: 0xffd8_cd23, alpha_base: 0.25, height: 6.0, network_flags: 128, path_type: 4 },
    TravelTypeAttrs { color: 0xffd8_cd23, alpha_base: 0.25, height: 6.0, network_flags: 768, path_type: 6 },
    TravelTypeAttrs { color: 0xff5d_82b9, alpha_base: 0.25, height: 6.0, network_flags: 768, path_type: 7 },
];

/// The legend buttons are read via `GetButtonToggleState`, in this order: 0xebb0f666 selects the alternative route. Then the mask starts at `b | 0xfffffffe` (button 0x2bb0f616), and each button turned off clears its bits.
pub const ROUTE_MASK_BUTTONS: [(u32, u32); 8] = [
    (0x4bb0_f628, 0x2),
    (0xebb0_f630, 0x4),
    (0x4bb9_1326, 0x8),
    (0x6bb9_1318, 0x10),
    (0x2bb9_131f, 0x20),
    (0xabb0_f639, 0xc0),
    (0x4c08_1783, 0x100),
    (0x0000_0001, 0x8000_0000),
];

/// The alternative route flag and the type mask for showing all routes that intersect the city rectangle.
pub fn route_buttons_21a(legend: &dyn WinInterface) -> (bool, u32) {
    use av_win::controls::utils::get_button_toggle_state as on;
    let alt = on(legend, 0xebb0_f666);
    let mut m = u32::from(on(legend, 0x2bb0_f616)) | 0xffff_fffe;
    for (id, bits) in ROUTE_MASK_BUTTONS {
        if !on(legend, id) {
            m &= !bits;
        }
    }
    (alt, m)
}

/// Tests whether the `GetSourceCells` corners intersect a rectangle, as used by the trip volume calculation and the show-all-routes query. `x1 > r.x2 || r.x1 > x2 || y1 > r.y2` gives false; otherwise the result is `y2 >= r.y1`.
pub fn source_cells_intersect_21a(c: &GridRect<i32>, r: &GridRect<i32>) -> bool {
    if c.x1 > r.x2 || r.x1 > c.x2 || c.y1 > r.y2 {
        return false;
    }
    c.y2 >= r.y1
}

// walk_safe_lots moved to av_city::query_helpers (step 3a; the city detail manager and the
// traffic network map use it too).

impl ViewInputControlQuery {
    /// Does nothing without a path view. Otherwise clears the paths and shows all routes that intersect the stored city rectangle.
    pub fn update_paths(&self) {
        let Some(pv) = self.path_view.borrow().clone() else { return };
        query_path_view(&pv).borrow_mut().clear_paths();
        let r = self.query_rect();
        self.show_all_routes_that_intersect_city_rect(&GridRect { x1: r[0], y1: r[1], x2: r[2], y2: r[3] });
    }

    /// Shows every route that intersects the city rectangle. Reads the zoom and rotation. Without a path view, creates one, initialises it and registers it with the renderer (layer 5, priority 1000). Sets the thickness from the zoom table. The alternative route and type mask come from the legend buttons (`route_buttons_21a`).
    /// Then iterates the lots from the safe lot iterator, and the connections from the neighbour simulation's `GetAllConnections` (in that order). Each is handled through `AsTrafficSource`. The source centre is the average of the cell centres of the `GetSourceCells` corners, computed twice, at the altitude from `SafeGetAltitude`. Each trip whose flag bits `& 0xa` equal 8, and whose source crosses the rectangle or for which `DoesRouteCrossCell` is true, is drawn with `MakeRoutePath`, using the source, trip, centre, altitude and mask.
    pub fn show_all_routes_that_intersect_city_rect(&self, rect: &GridRect<i32>) {
        let city = ctx().city();
        let terrain = city.get_terrain();
        let (mut zoom, mut rotation) = (0i32, 0i32);
        av_iface::services::ctx().view_utility_statics().get_zoom_and_rotation(&mut zoom, &mut rotation);
        if self.path_view.borrow().is_none() {
            // Creates a new path view and takes a reference. Any previous view (null here) would be released. Initialises the view, then registers it with the renderer (`AddViewObject`, layer 5, priority 1000).
            let q = QueryPathView::new();
            *self.path_view.borrow_mut() = Some(q.clone());
            q.pv.borrow_mut().init();
            let r = ctx().renderer();
            let r = r.clone();
            r.add_view_object(q.as_view_object().as_ref(), 5, 1000);
        }
        let pv = self.path_view.borrow().clone().expect("+0xe0");
        query_path_view(&pv).borrow_mut().set_thickness(ROUTE_THICKNESS_BY_ZOOM[zoom.wrap::<usize>()]);
        let legend = self.legend.borrow().clone().expect("+0x70 legend (the original does not test)");
        let (alt, mask) = route_buttons_21a(&*legend);
        let show_source = |this: &Self, ts: &Rc<dyn TrafficSource>| {
            let list = ts.get_trip_data_list();
            let first = ts.get_source_cells();
            let inter = source_cells_intersect_21a(&ts.get_source_cells(), rect);
            let (mut ax, mut az, mut bx, mut bz) = (0f32, 0f32, 0f32, 0f32);
            city.cell_center_to_position(first.x1, first.y1, &mut ax, &mut az);
            city.cell_center_to_position(first.x2, first.y2, &mut bx, &mut bz);
            let cx = (ax + bx) * 0.5;
            let cz = (az + bz) * 0.5;
            let y = safe_get_altitude(&**terrain.as_ref().expect("GetTerrain (the original does not test)"), cx, cz);
            let trips: Vec<Rc<TripData>> = list.borrow().clone();
            for t in &trips {
                if t.byte_36 & 0xa == 8 && (inter || this.does_route_cross_cell(t, rect, alt)) {
                    this.make_route_path(ts, t, Vector3 { x: cx, y, z: cz }, alt, mask);
                }
            }
        };
        let lm = ctx().lot_manager();
        walk_safe_lots(&*lm, |lot| {
            if let Some(ts) = lot.as_traffic_source() {
                show_source(self, &ts);
            }
        });
        let mut conns = Vec::new();
        ctx().neighbors_sim().get_all_connections(&mut conns);
        for c in &conns {
            if let Some(ts) = c.as_traffic_source() {
                show_source(self, &ts);
            }
        }
    }

    /// Draws the trip's route on the path view. The pointer is not null-checked. The body is in [`Self::make_route_path_into`].
    pub fn make_route_path(&self, ts: &Rc<dyn TrafficSource>, trip: &TripData, pos: Vector3, alt: bool, mask: u32) {
        let pv = self.path_view.borrow().clone().expect("+0xe0: cSC4PathView (the original does not test)");
        let mut view = query_path_view(&pv).borrow_mut();
        self.make_route_path_into(&mut *view, ts, trip, pos, alt, mask);
    }

    /// Body of `make_route_path`, drawing into a path view through `NewPath` and `AddPathVertex` (via `FerryPathSink`), so tests can record the calls.
    /// With `alt` set and bit 0 of the trip flags cleared, the route is the alternate one. Its start is the destination cell's centre and its end is `pos`, at the altitude of `SafeGetAltitude(0, 0)`. Known bug: this reads a field that is still zeroed. Otherwise the route is the primary one, starting at `pos` and ending at the destination, and 'reversed' is `alt`.
    /// For each route point, outside a direction segment (when the direction-segment field is zero), a non-null `GetFerryRouteBetweenTiles(previous, current)` draws the ferry (only with bit 31 of the mask) and marks the previous type as 10. Then the first tile info of the cell (`SafeGetTileInfoAtCell`, walking the chain) whose occupant `HasAnyNetworkFlag` matches gives `GetPathInfo`/`GetBestPath`, using the type's path type, edges and last point. The path's ends (or `GetPathMidpoint` on edge 0xff) are used, plus the type's height. Without such a tile, the cell's centre (inside the map) is used with `SafeGetAltitude`.
    /// A type outside the mask does not draw. A new type, or the third point at a multiple of 8 in the direction, opens a `NewPath` with the type's color and the alpha `(1 - powf(1 - k, trips + 1)) * 255`.
    pub fn make_route_path_into(
        &self,
        pv: &mut dyn ::av_networks::network_layout_view::FerryPathSink,
        ts: &Rc<dyn TrafficSource>,
        trip: &TripData,
        pos: Vector3,
        alt: bool,
        mask: u32,
    ) {
        use ::av_automata::compressed_route_reader::{CompressedRouteReader, UncompressedData};
        let tnm = ctx().try_traffic_network_map();
        let city = ctx().city();
        let terrain = city.get_terrain().expect("GetTerrain (the original does not test)");
        let zero = Vector3 { x: 0.0, y: 0.0, z: 0.0 }; // k_zero
        let (mut a, mut b, mut c, mut d) = (zero, zero, zero, zero); // -0x70, -0xb0, -0x60, -0x48
        let count_x = city.cell_count_x();
        let count_z = city.cell_count_z();
        let src = ts.get_source_cells();
        // rax of GetSourceCells: x1 in the low 16 bits, y1 in bits 32..47.
        let (sx, sz) = (src.x1.trunc::<i16>(), src.y1.trunc::<i16>());
        let mut rd = CompressedRouteReader::default();
        let (reverse, first_from_seg, mut px, mut pz, ex, ez);
        if trip.byte_36 & 1 == 0 && alt {
            rd.set_data(&trip.vec_18);
            b = pos;
            (px, pz, ex, ez) = (trip.short_38, trip.short_3a, sx, sz);
            b.y = safe_get_altitude(&*terrain, d.x, d.z);
            city.cell_center_to_position(i32::from(trip.short_38), i32::from(trip.short_3a), &mut a.x, &mut a.z);
            first_from_seg = true;
            reverse = false;
        } else {
            reverse = alt;
            rd.set_data(&trip.vec_0);
            a = pos;
            (ex, ez) = (trip.short_38, trip.short_3a);
            a.y = safe_get_altitude(&*terrain, pos.x, pos.z);
            city.cell_center_to_position(i32::from(trip.short_38), i32::from(trip.short_3a), &mut b.x, &mut b.z);
            (px, pz) = (sx, sz);
            first_from_seg = false;
        }
        d = a;
        let mut ud = UncompressedData::default();
        let mut prev: u8 = 9; // r12b
        let mut drawing = true; // -0x29
        let alpha = |k: f32| -> u32 {
            let p = framework::x86_libm::powf(1.0f32 - k, trip.value_30.to_f32_lossy() + 1.0f32);
            (((1.0 - f64::from(p)) * 255.0).trunc_sat::<i32>().cast_unsigned()).wrapping_shl(24)
        };
        if rd.get_next(&mut ud) {
            let flags: u32 = if reverse { 1 } else { 2 }; // -0xc0
            let mut n: u32 = 0; // r15d
            loop {
                if ud.in_run == 0 {
                    let tsim = ctx().traffic_sim();
                    if let Some(ferry) = tsim.get_ferry_route_between_tiles(
                        i32::from(px),
                        i32::from(pz),
                        i32::from(ud.x),
                        i32::from(ud.z),
                    ) {
                        let mut e = zero; // -0xe8
                        if (mask.cast_signed()) < 0 {
                            e.y = (f64::from(terrain.get_sea_level()) + 0.2).to_f32_lossy();
                            let p = framework::x86_libm::pow(0.75, f64::from(trip.value_30) + 1.0);
                            let al = (((1.0 - p) * 255.0).trunc_sat::<i32>().cast_unsigned()).wrapping_shl(24);
                            pv.new_path(al | 0x00a8_00ff, 0.2f32, 0);
                            let mut r2 = CompressedRouteReader::default();
                            r2.set_data(&ferry);
                            let mut u2 = UncompressedData::default();
                            if r2.get_next(&mut u2) {
                                let mut add = true;
                                loop {
                                    let cur = add;
                                    if cur {
                                        city.cell_center_to_position(
                                            i32::from(u2.x),
                                            i32::from(u2.z),
                                            &mut e.x,
                                            &mut e.z,
                                        );
                                        pv.add_path_vertex(&e);
                                    }
                                    add = !cur;
                                    if !r2.get_next(&mut u2) {
                                        if !cur {
                                            pv.add_path_vertex(&e);
                                        }
                                        break;
                                    }
                                }
                            } else {
                                pv.add_path_vertex(&e);
                            }
                        }
                        prev = 10;
                    }
                }
                (px, pz) = (ud.x, ud.z);
                // Unlike the original game, which reads past the table for type >= 9, this panics.
                let at = &travel_type_attrs(ud.flags as usize);
                let tnm = tnm.as_ref().expect("SL::spTrafficNetworkMap (the original does not test)");
                let mut node = tnm.safe_get_tile_info_at_cell(i32::from(ud.x), i32::from(ud.z));
                let mut found = None;
                while let Some(t) = node {
                    let occ = t.network_occupant();
                    if let Some(o) = occ
                        && o.has_any_network_flag(at.network_flags)
                    {
                        found = Some(o);
                        break;
                    }
                    node = t.next();
                }
                let path = found.and_then(|o| o.get_path_info()).and_then(|pi| {
                    let (e1, e2) = if reverse {
                        (ud.next_direction, ud.prev_direction)
                    } else {
                        (ud.prev_direction, ud.next_direction)
                    };
                    pi.get_best_path(PathInfoPathType(at.path_type), e1, e2, &d, None, None).map(|p| (pi, p))
                });
                if let Some((pi, path)) = path {
                    // Known divergence: a path with no points reads outside the vector.
                    let pts = &path.points;
                    let (first, last) = (pts.first().copied().unwrap_or(c), pts.last().copied().unwrap_or(c));
                    if ud.prev_direction == 0xff {
                        pi.get_path_midpoint(Some(pts), &mut c);
                    } else {
                        c = if reverse { last } else { first };
                    }
                    if ud.next_direction == 0xff {
                        pi.get_path_midpoint(Some(pts), &mut d);
                    } else {
                        d = if reverse { first } else { last };
                    }
                    let h = at.height;
                    c.y += h;
                    d.y += h;
                    let on = 1u32.wrapping_shl(u32::from(ud.flags)) & mask != 0;
                    drawing = on;
                    if on {
                        let edge = if n < 2 {
                            false
                        } else if ud.prev_direction & 1 != 0 {
                            ud.z.trailing_zeros() >= 3
                        } else {
                            ud.x.trailing_zeros() >= 3
                        };
                        if ud.flags != prev || edge {
                            pv.new_path(at.color & 0x00ff_ffff | alpha(at.alpha_base), h, flags);
                            if prev == 9 {
                                if first_from_seg {
                                    a.y = c.y - h;
                                }
                                pv.add_path_vertex(&Vector3 { x: a.x, y: a.y + h, z: a.z });
                            }
                            pv.add_path_vertex(&c);
                            n = 0;
                        }
                        if ud.prev_direction != 0xff
                            && ud.next_direction != 0xff
                            && ud.next_direction != (ud.prev_direction.wrapping_add(2) & 3)
                        {
                            let mut g = zero;
                            pi.get_path_midpoint(Some(pts), &mut g);
                            let y5 = h + g.y;
                            let x0 = (c.x + d.x) * 0.25;
                            let x1 = (c.y + d.y) * 0.25;
                            let x2 = (c.z + d.z) * 0.25;
                            g = Vector3 { x: g.x * 0.5 + x0, y: y5 * 0.5 + x1, z: g.z * 0.5 + x2 };
                            pv.add_path_vertex(&g);
                        }
                        pv.add_path_vertex(&d);
                    }
                } else if count_z > i32::from(ud.z) && count_x > i32::from(ud.x) && (ud.x | ud.z) >= 0 {
                    let mut f = zero;
                    city.cell_center_to_position(i32::from(ud.x), i32::from(ud.z), &mut f.x, &mut f.z);
                    let h = at.height;
                    f.y = safe_get_altitude(&*terrain, f.x, f.z) + h;
                    if ud.flags != prev {
                        if drawing && prev <= 8 {
                            pv.add_path_vertex(&f);
                        }
                        let on = 1u32.wrapping_shl(u32::from(ud.flags)) & mask != 0;
                        drawing = on;
                        if on {
                            pv.new_path(at.color & 0x00ff_ffff | alpha(at.alpha_base), h, flags);
                            pv.add_path_vertex(&f);
                            n = 0;
                        }
                    }
                    d = f;
                }
                prev = ud.flags;
                n = n.wrapping_add(1);
                if !rd.get_next(&mut ud) {
                    break;
                }
            }
            if !drawing {
                return;
            }
        }
        if count_x > i32::from(ex) && (ex | ez) >= 0 && count_z > i32::from(ez) && prev <= 8 {
            b.y = d.y;
            pv.add_path_vertex(&b);
        }
    }

    /// Static helper that collects the headlines for a building occupant into the map. Calls `AsPropertyHolder` (result discarded), looks up the occupant's lot through the lot manager's `GetOccupantLot`, and, if there is a lot, gathers its `GetLotHeadlines`.
    pub fn get_building_occupant_headlines(occ: &Rc<dyn OccupantInterface>, out: &mut LotHeadlines) {
        let _ = occ.as_property_holder();
        let lm = ctx().lot_manager();
        if let Some(lot) = lm.get_occupant_lot(Some(occ)) {
            Self::get_lot_headlines(&lot, out);
        }
    }

    /// Static: gathers the headlines as above and joins them with `join_building_headlines`. Nothing reads a return value here.
    pub fn get_building_occupant_headlines_text(occ: &Rc<dyn OccupantInterface>, s: &mut EngineString) {
        let mut m = LotHeadlines::new();
        Self::get_building_occupant_headlines(occ, &mut m);
        join_building_headlines(&m, s);
    }
}

#[cfg(test)]
mod tests_headlines_and_trip_volume;

// The SetOrGet calculations for the R9-O0-12c/d sheets and the slider. They keep the same order of operations and are checked by `tests_set_or_get_values`.

/// Jail cell count: converts the int to f32, multiplies by 0.8, then truncates to a 64-bit integer.
pub fn jail_cells_12(cap: i32) -> i64 {
    cvtt_i64_09b(cap.to_f32_lossy() * JAIL_CELL_FACTOR)
}
/// Jail inmate count: the u32 capacity, widened, times the percentage.
pub fn jail_inmates_12(pct: f32, cap: u32) -> i64 {
    cvtt_i64_09b(u64::from(cap).to_f32_lossy() * pct)
}
/// Scaled count: the f32 factor multiplied by the value.
pub fn scaled_count_12(v: f32, scale: f32) -> i64 {
    cvtt_i64_09b(scale * v)
}
/// `num * 100 / den` in u32 (`imull`, `divl`), 0 with a zero denominator.
pub fn percent_u32_12(num: u32, den: u32) -> u32 {
    num.wrapping_mul(100).checked_div(den).unwrap_or(0)
}
/// Recycling center percent of capacity.
pub fn recycling_percent_12(produced: i64, recycled: i64, cap: f32) -> i64 {
    let ratio = if produced == 0 { 0.0f32 } else { recycled.to_f32_lossy() / produced.to_f32_lossy() };
    let mut v = 0.0f32;
    if cap > 0.0f32 {
        v = ratio / cap;
        if v > 1.0f32 {
            v = 1.0;
        }
    }
    cvtt_i64_09b(v * 100.0f32)
}
/// Trash recycled per recycling center: integer division by the number of centers.
pub fn recycling_trash_12(recycled: i64, scale: f32, count: i32) -> i64 {
    if count == 0 { 0 } else { cvtt_i64_09b(scale * recycled.to_f32_lossy()).wrapping_div(i64::from(count)) }
}
/// Cost per unit: the cost converted to f64, divided by the units converted from u32.
pub fn cost_per_unit_12(cost: i64, units: u32) -> f64 {
    cost.to_f64_lossy() / u64::from(units).to_f64_lossy()
}
/// `cvttss2si(p * 100.0f)`.
pub fn pct100_12(p: f32) -> i64 {
    cvtt_i64_09b(p * 100.0f32)
}
/// Transit station usage percent: the u32 inputs are widened before conversion to f32.
pub fn transit_usage_12(ok: bool, f4: i32, fc: i32) -> i64 {
    if ok && f4 != 0 {
        cvtt_i64_09b(
            u64::from(fc.cast_unsigned()).to_f32_lossy() / u64::from(f4.cast_unsigned()).to_f32_lossy() * 100.0f32,
        )
    } else {
        0
    }
}
/// Landmark maintenance: the cost converted to f32, times the funding percentage.
pub fn landmark_maintenance_12(cost: i64, pct: f32) -> i64 {
    cvtt_i64_09b(cost.to_f32_lossy() * pct)
}
/// The pinned cell for neighbour connection congestion.
pub fn congestion_cell_12(x: i32, z: i32, max_x: i32, max_z: i32) -> (i32, i32) {
    let cx = if x < 0 { 0 } else { x };
    let cx = if cx > max_x { max_x } else { cx };
    let cz = if z > 0 { z } else { 0 };
    let cz = if cz > max_z { max_z } else { cz };
    (cx, cz)
}
/// The congestion as a percentage: `(float)v / 255.0f * 100.0f`.
pub fn congestion_percent_12(v: u8) -> i64 {
    cvtt_i64_09b(f32::from(v) / 255.0f32 * 100.0f32)
}
/// Commodity amount for a neighbour connection deal: the amount converted to f32, times the scale.
pub fn commodity_amount_12(amount: i32, scale: f32) -> i64 {
    cvtt_i64_09b(amount.to_f32_lossy() * scale)
}
/// Customers as a percentage of capacity: current count × 100.0 ÷ capacity.
pub fn customers_percent_12(cur: u32, cap: u32) -> i64 {
    cvtt_i64_09b(u64::from(cur).to_f32_lossy() * 100.0f32 / u64::from(cap).to_f32_lossy())
}
/// Scales money by the slider percentage: `(float)money * ((float)v / 100.0f) + 0.5f`.
pub fn slider_money_12(value: i32, money: i64) -> i64 {
    let frac = value.to_f32_lossy() / 100.0f32;
    cvtt_i64_09b(money.to_f32_lossy() * frac + 0.5f32)
}
/// Scales money by the percentage as `(double)v / 100.0 * (double)money`.
pub fn dialog_money_12(value: i32, money: f64) -> i64 {
    cvtt_f64_i64_12(f64::from(value) / 100.0 * money)
}

/// The cell's lot and the city's airport developer (true) or seaport developer (false), for the
/// `SetOrGetAirport`*/Seaport* (the lot manager's `get_lot`).
fn port_lot_12(x: i32, z: i32) -> Option<Rc<dyn LotInterface>> {
    ctx().lot_manager().get_lot(x, z, false)
}

fn port_usage_12(lot: &Rc<dyn LotInterface>, airport: bool) -> (u32, u32) {
    let city = ctx().city();
    let (mut used, mut cap) = (0u32, 0u32);
    if airport {
        city.get_airport_developer()
            .expect("GetAirportDeveloper (the original does not test)")
            .get_airport_usage_values(Some(lot), &mut used, &mut cap);
    } else {
        city.get_seaport_developer()
            .expect("GetSeaportDeveloper (the original does not test)")
            .get_seaport_usage_values(Some(lot), &mut used, &mut cap);
    }
    (used, cap)
}

/// Gets the transit switch query data of the occupant's cell. The occupant's position is read and
/// converted to a cell with its x and z values. The original zeroes only its first word beforehand.
fn transit_query_12(occ: Option<&Rc<dyn OccupantInterface>>) -> (bool, TrafficSimulator_TransitSwitchQueryData) {
    let occ = occ.expect("cISC4Occupant* (the original does not test)");
    let mut q = TrafficSimulator_TransitSwitchQueryData::default();
    let mut p = [0f32; 3];
    occ.get_position(&mut p);
    let (mut x, mut z) = (0i32, 0i32);
    ctx().city().position_to_cell(p[0], p[2], &mut x, &mut z);
    let ok = ctx().traffic_sim().get_transit_switch_query_data(x.cast_unsigned(), z.cast_unsigned(), &mut q);
    (ok, q)
}

/// Gets the dispatches at the station from the dispatch source of a simulator, found by querying
/// for its interface. The third value is the vehicles.
fn dispatch_count_12<S: Object + ?Sized>(sim: &Rc<S>, occ: Option<&Rc<dyn OccupantInterface>>) -> Option<u32> {
    let ds = framework::concrete_slot::role_of::<dyn DispatchSource, _>(sim)?;
    let (mut a, mut b, mut c) = (0u32, 0u32, 0u32);
    ds.get_dispatches_at_station(occ, Some(&mut a), Some(&mut b), Some(&mut c));
    Some(c)
}

impl ViewInputControlQuery {
    /// Sets up the child slider window of the given ID: sets its range (minimum and maximum only when min < max), sets its value to v+1 and then to v, and brings it to the front.
    /// The function, the value in simoleons and, when IDs are given, the IDs are passed to the slider window.
    /// Then the text of the window at ID + 0x100 receives `(i64)((float)money * ((float)v / 100.0f) + 0.5f)`.
    /// The function is stored in the variant as its [`SliderFunction::handle`], zero when there is none.
    #[allow(clippy::too_many_arguments)]
    pub fn set_slider_control_value(
        win: Option<&dyn WinInterface>,
        id: u32,
        min: i32,
        max: i32,
        value: i32,
        money: i64,
        _occ: Option<&Rc<dyn OccupantInterface>>,
        func: Option<SliderFunction>,
        ids: Option<&[u32]>,
    ) -> bool {
        let Some(win) = win else { return false };
        let Some(c) = win.get_child_as_recursive(id, IID_IGZ_WIN_SLIDER) else { return false };
        with_slider_12(&c, |s| {
            if min < max {
                s.set_minimum_value(min);
                s.set_maximum_value(max);
            }
            s.set_value(value.wrapping_add(1));
            s.set_value(value);
        });
        c.pull_to_front();
        let set = |key: u32, v: framework::variant::VariantValue| {
            let var = c.get_param(key).unwrap_or_default();
            *var.borrow_mut() = v;
            c.set_param(key, Some(var));
        };
        set(PARAM_SLIDER_FUNCTION, framework::variant::VariantValue::VoidPtr(func.map_or(0, SliderFunction::handle)));
        set(PARAM_SLIDER_MONEY, framework::variant::VariantValue::Sint64(money));
        if let Some(ids) = ids {
            set(PARAM_SLIDER_IDS, framework::variant::VariantValue::ArrayUint32(ids.to_vec()));
        }
        Self::set_static_control_simoleons(Some(win), id.wrapping_add(0x100), slider_money_12(value, money))
    }

    /// In get mode returns true. Without a dispatch source in the fire protection sim, returns false; otherwise returns the third value of `GetDispatchesAtStation`.
    pub fn set_or_get_fire_station_engine_count(
        win: &dyn WinInterface,
        id: u32,
        set: bool,
        occ: Option<&Rc<dyn OccupantInterface>>,
    ) -> bool {
        if !set {
            return true;
        }
        let sim = ctx().fire_protection_sim();
        let Some(n) = dispatch_count_12(&sim, occ) else { return false };
        Self::set_static_control_numeric(Some(win), id, n)
    }

    /// Returns the station funding in simoleons as a signed int.
    pub fn set_or_get_fire_station_maintenance_cost(
        win: &dyn WinInterface,
        id: u32,
        set: bool,
        occ: Option<&Rc<dyn OccupantInterface>>,
    ) -> bool {
        if !set {
            return true;
        }
        let mut f = 0i32;
        ctx().fire_protection_sim().get_station_funding(occ, Some(&mut f), None);
        Self::set_static_control_simoleons(Some(win), id, i64::from(f))
    }

    /// Returns the police station arrest count.
    pub fn set_or_get_police_station_arrest_count(
        win: &dyn WinInterface,
        id: u32,
        set: bool,
        occ: Option<&Rc<dyn OccupantInterface>>,
    ) -> bool {
        if !set {
            return true;
        }
        let n = ctx().police_sim().get_police_station_arrest_count(occ);
        Self::set_static_control_numeric(Some(win), id, n.cast_unsigned())
    }

    /// Returns the police station crime count.
    pub fn set_or_get_police_station_crime_count(
        win: &dyn WinInterface,
        id: u32,
        set: bool,
        occ: Option<&Rc<dyn OccupantInterface>>,
    ) -> bool {
        if !set {
            return true;
        }
        let n = ctx().police_sim().get_police_station_crime_count(occ);
        Self::set_static_control_numeric(Some(win), id, n.cast_unsigned())
    }

    /// Returns the engine count, taken from the police sim, as the patrol car count.
    pub fn set_or_get_police_station_patrol_car_count(
        win: &dyn WinInterface,
        id: u32,
        set: bool,
        occ: Option<&Rc<dyn OccupantInterface>>,
    ) -> bool {
        if !set {
            return true;
        }
        let sim = ctx().police_sim();
        let Some(n) = dispatch_count_12(&sim, occ) else { return false };
        Self::set_static_control_numeric(Some(win), id, n)
    }

    /// Returns the station funding of the police sim as the maintenance cost.
    pub fn set_or_get_police_station_maintenance_cost(
        win: &dyn WinInterface,
        id: u32,
        set: bool,
        occ: Option<&Rc<dyn OccupantInterface>>,
    ) -> bool {
        if !set {
            return true;
        }
        let mut f = 0i32;
        ctx().police_sim().get_station_funding(occ, Some(&mut f), None);
        Self::set_static_control_simoleons(Some(win), id, i64::from(f))
    }

    /// Returns the jail cell count as the jail capacity times 0.8 in float, truncated to i64: `(i64)((float)GetJailCapacity * 0.8f)`.
    pub fn set_or_get_jail_cell_count(
        win: &dyn WinInterface,
        id: u32,
        set: bool,
        occ: Option<&Rc<dyn OccupantInterface>>,
    ) -> bool {
        if !set {
            return true;
        }
        let cap = ctx().police_sim().get_jail_capacity_for_occupant(occ);
        Self::set_static_control_numeric(Some(win), id, jail_cells_12(cap).trunc::<u32>())
    }

    /// Returns the inmate count as the capacity times the jailed percentage, `(i64)(cap * pct)`, reading `GetJailedPercentage` then `GetJailCapacity` (u32 widened to 64 bits).
    pub fn set_or_get_jail_inmate_count(
        win: &dyn WinInterface,
        id: u32,
        set: bool,
        occ: Option<&Rc<dyn OccupantInterface>>,
    ) -> bool {
        if !set {
            return true;
        }
        let ps = ctx().police_sim();
        let pct = ps.get_jailed_percentage();
        let cap = ps.get_jail_capacity_for_occupant(occ).cast_unsigned();
        Self::set_static_control_numeric(Some(win), id, jail_inmates_12(pct, cap).trunc::<u32>())
    }

    /// Returns the jail's current upkeep cost in simoleons.
    pub fn set_or_get_jail_maintenance_cost(
        win: &dyn WinInterface,
        id: u32,
        set: bool,
        occ: Option<&Rc<dyn OccupantInterface>>,
    ) -> bool {
        if !set {
            return true;
        }
        let c = ctx().police_sim().get_jail_current_upkeep_cost(occ);
        Self::set_static_control_simoleons(Some(win), id, c)
    }

    /// In get mode returns true.
    /// Without the purposes list property (a list of u32) returns false; otherwise sums the cost of each budget item found for those purposes, looked up on the budget sim.
    pub fn set_or_get_occupant_cost(
        win: &dyn WinInterface,
        id: u32,
        set: bool,
        occ: Option<&Rc<dyn OccupantInterface>>,
    ) -> bool {
        if !set {
            return true;
        }
        let occ = occ.expect("cISC4Occupant* (the original does not test)");
        let Some(purposes) = property_u32_vec_12(occ.as_property_holder().as_ref(), PROP_BUDGET_ITEM_PURPOSES) else {
            return false;
        };
        let bs = ctx().budget_sim();
        let mut sum = 0i64;
        for p in purposes {
            let mut item = BudgetSimulator_BudgetItem::default();
            if bs.get_budget_item_for_purpose(occ.as_property_holder().as_ref(), p, &mut item) {
                sum = sum.wrapping_add(item.cost);
            }
        }
        Self::set_static_control_simoleons(Some(win), id, sum)
    }

    /// Without an occupant returns false; otherwise uses the corner (x1, y1) of `GetBoundingCityCells` as the air traffic volume via `SetOrGetAirportAirTrafficVolume`.
    pub fn set_or_get_airport_occupant_air_traffic_volume(
        win: &dyn WinInterface,
        id: u32,
        set: bool,
        occ: Option<&Rc<dyn OccupantInterface>>,
    ) -> bool {
        let Some(o) = occ else { return false };
        let mut r = GridRect::<i32>::default();
        o.get_bounding_city_cells(&mut r);
        Self::set_or_get_airport_air_traffic_volume(win, id, set, r.x1, r.y1)
    }

    /// In get mode returns true. Without a lot the value is 0.
    /// Otherwise sums the first signed 32-bit value of the pollution property of the occupants in the lot's rectangle (`GetOccupantsByStandardCityCells`, type 0, mask -1) and writes the maximum of that sum and 0.
    pub fn set_or_get_airport_noise_pollution(win: &dyn WinInterface, id: u32, set: bool, x: i32, z: i32) -> bool {
        if !set {
            return true;
        }
        let Some(lot) = port_lot_12(x, z) else { return Self::set_static_control_numeric(Some(win), id, 0) };
        let mut r = GridRect::<i32>::default();
        lot.get_bounding_rect(&mut r);
        let om = ctx().occupant_manager();
        let mut list = Vec::new();
        om.get_occupants_by_standard_city_cells(&mut list, Some(&[r.x1, r.y1]), Some(&[r.x2, r.y2]), 0, u32::MAX);
        let mut sum = 0i32;
        for o in &list {
            if let Some(v) = occupant_sint32_property_12(&**o, PROP_POLLUTION_AT_CENTER) {
                sum = sum.wrapping_add(v[0]);
            }
        }
        om.release_occupant_list(&mut list);
        Self::set_static_control_numeric(Some(win), id, sum.max(0).cast_unsigned())
    }

    /// Uses the curve [(0, 0), (256, 256)], with its points swapped when the `prop` property is present.
    /// The mayor rating, read from the aura sim as a signed char, goes through this curve and is truncated on output.
    pub fn set_or_get_goofy_stat(
        win: &dyn WinInterface,
        id: u32,
        set: bool,
        h: Option<&Rc<dyn PropertyHolderInterface>>,
        prop: u32,
    ) -> bool {
        if !set {
            return true;
        }
        let mut curve = ResponseCurve::new();
        curve.set_response_curve_data(&[GridPoint { x: 0.0, y: 0.0 }, GridPoint { x: 256.0, y: 256.0 }]);
        if let Some(p) = h.expect("cISCPropertyHolder* (the original does not test)").get_property(prop) {
            curve.set_response_curve_data_from_property(Some(&*p));
        }
        let rating = ctx().aura_sim().get_mayor_rating().trunc::<i8>();
        let v = curve_output_07b(&curve, i32::from(rating).to_f32_lossy());
        Self::set_static_control_numeric(Some(win), id, cvtt_i64_09b(v).trunc::<u32>())
    }

    /// Without a lot returns false; otherwise returns the airport's maintenance cost (`GetMaintenanceCost`) in simoleons.
    pub fn set_or_get_airport_maintenance_cost(win: &dyn WinInterface, id: u32, set: bool, x: i32, z: i32) -> bool {
        if !set {
            return true;
        }
        let Some(lot) = port_lot_12(x, z) else { return false };
        let dev = ctx().city().get_airport_developer();
        let c = dev.expect("GetAirportDeveloper (the original does not test)").get_maintenance_cost(Some(&lot));
        Self::set_static_control_simoleons(Some(win), id, c)
    }

    /// Returns the usage value from `GetAirportUsageValues`.
    pub fn set_or_get_airport_usage(win: &dyn WinInterface, id: u32, set: bool, x: i32, z: i32) -> bool {
        if !set {
            return true;
        }
        let Some(lot) = port_lot_12(x, z) else { return false };
        Self::set_static_control_numeric(Some(win), id, port_usage_12(&lot, true).0)
    }

    /// Returns the capacity value from `GetAirportUsageValues`.
    pub fn set_or_get_airport_capacity(win: &dyn WinInterface, id: u32, set: bool, x: i32, z: i32) -> bool {
        if !set {
            return true;
        }
        let Some(lot) = port_lot_12(x, z) else { return false };
        Self::set_static_control_numeric(Some(win), id, port_usage_12(&lot, true).1)
    }

    /// Returns the usage value from `GetSeaportUsageValues`.
    pub fn set_or_get_seaport_usage(win: &dyn WinInterface, id: u32, set: bool, x: i32, z: i32) -> bool {
        if !set {
            return true;
        }
        let Some(lot) = port_lot_12(x, z) else { return false };
        Self::set_static_control_numeric(Some(win), id, port_usage_12(&lot, false).0)
    }

    /// Returns the capacity value from `GetSeaportUsageValues`.
    pub fn set_or_get_seaport_capacity(win: &dyn WinInterface, id: u32, set: bool, x: i32, z: i32) -> bool {
        if !set {
            return true;
        }
        let Some(lot) = port_lot_12(x, z) else { return false };
        Self::set_static_control_numeric(Some(win), id, port_usage_12(&lot, false).1)
    }

    /// Returns the corner of `GetBoundingCityCells` used as the sea traffic volume in `SetOrGetSeaportSeaTrafficVolume`.
    pub fn set_or_get_seaport_occupant_sea_traffic_volume(
        win: &dyn WinInterface,
        id: u32,
        set: bool,
        occ: Option<&Rc<dyn OccupantInterface>>,
    ) -> bool {
        let Some(o) = occ else { return false };
        let mut r = GridRect::<i32>::default();
        o.get_bounding_city_cells(&mut r);
        Self::set_or_get_seaport_sea_traffic_volume(win, id, set, r.x1, r.y1)
    }

    /// Returns the seaport's maintenance cost (`GetMaintenanceCost`).
    pub fn set_or_get_seaport_maintenance_cost(win: &dyn WinInterface, id: u32, set: bool, x: i32, z: i32) -> bool {
        if !set {
            return true;
        }
        let Some(lot) = port_lot_12(x, z) else { return false };
        let dev = ctx().city().get_seaport_developer();
        let c = dev.expect("GetSeaportDeveloper (the original does not test)").get_maintenance_cost(Some(&lot));
        Self::set_static_control_simoleons(Some(win), id, c)
    }

    /// Returns the second signed 32-bit value of the pollution property; without it returns false.
    pub fn set_or_get_water_pollution_volume(
        win: &dyn WinInterface,
        id: u32,
        set: bool,
        occ: Option<&Rc<dyn OccupantInterface>>,
    ) -> bool {
        if !set {
            return true;
        }
        let occ = occ.expect("cISC4Occupant* (the original does not test)");
        let Some(v) = occupant_sint32_property_12(&**occ, PROP_POLLUTION_AT_CENTER) else { return false };
        let w = *v.get(1).expect("RefSint32()[1] (the original reads out of bounds with a short array)");
        Self::set_static_control_numeric(Some(win), id, w.cast_unsigned())
    }

    /// Estimates the current occupant capacity from the residential sim
    /// (`estimate_current_occupant_capacity`) before the `set` test.
    fn estimate_capacity_12(occ: Option<&Rc<dyn OccupantInterface>>) -> (u32, u32) {
        let (mut a, mut b) = (0u32, 0u32);
        ctx().residential_sim().estimate_current_occupant_capacity(occ, &mut a, &mut b);
        (a, b)
    }

    /// Reads `EstimateCurrentOccupantCapacity` before the set check, using its second value as the teacher count.
    pub fn set_or_get_school_teacher_count(
        win: &dyn WinInterface,
        id: u32,
        set: bool,
        occ: Option<&Rc<dyn OccupantInterface>>,
    ) -> bool {
        let (_, b) = Self::estimate_capacity_12(occ);
        if !set {
            return true;
        }
        Self::set_static_control_numeric(Some(win), id, b)
    }

    /// Uses the first value of `EstimateCurrentOccupantCapacity` as the desk count.
    pub fn set_or_get_school_desk_count(
        win: &dyn WinInterface,
        id: u32,
        set: bool,
        occ: Option<&Rc<dyn OccupantInterface>>,
    ) -> bool {
        let (a, _) = Self::estimate_capacity_12(occ);
        if !set {
            return true;
        }
        Self::set_static_control_numeric(Some(win), id, a)
    }

    /// The query data of the school (`hospital` false) or hospital, always queried; with
    /// `set` and a true query, the count in the text. Returns the query's or the text's value.
    fn query_data_count_12(
        win: &dyn WinInterface,
        id: u32,
        set: bool,
        occ: Option<&Rc<dyn OccupantInterface>>,
        hospital: bool,
    ) -> bool {
        let rs = ctx().residential_sim();
        let mut q = empty_query_09b();
        let r = if hospital { rs.get_hospital_query_data(occ, &mut q) } else { rs.get_school_query_data(occ, &mut q) };
        if set && r {
            return Self::set_static_control_numeric(Some(win), id, q.property_c_38);
        }
        r
    }

    /// Returns the student count from the school query data.
    pub fn set_or_get_school_student_count(
        win: &dyn WinInterface,
        id: u32,
        set: bool,
        occ: Option<&Rc<dyn OccupantInterface>>,
    ) -> bool {
        Self::query_data_count_12(win, id, set, occ, false)
    }

    /// Same code as the school student count.
    pub fn set_or_get_library_books_borrowed_count(
        win: &dyn WinInterface,
        id: u32,
        set: bool,
        occ: Option<&Rc<dyn OccupantInterface>>,
    ) -> bool {
        Self::query_data_count_12(win, id, set, occ, false)
    }

    /// Uses the first value of `EstimateCurrentOccupantCapacity` as the books-in-collection count.
    pub fn set_or_get_library_books_in_collection_count(
        win: &dyn WinInterface,
        id: u32,
        set: bool,
        occ: Option<&Rc<dyn OccupantInterface>>,
    ) -> bool {
        Self::set_or_get_school_desk_count(win, id, set, occ)
    }

    /// Uses the second value of `EstimateCurrentOccupantCapacity` as the doctor count, the same as the teacher count.
    pub fn set_or_get_hospital_doctor_count(
        win: &dyn WinInterface,
        id: u32,
        set: bool,
        occ: Option<&Rc<dyn OccupantInterface>>,
    ) -> bool {
        Self::set_or_get_school_teacher_count(win, id, set, occ)
    }

    /// Uses the first value of `EstimateCurrentOccupantCapacity` as the bed count, the same as the desk count.
    pub fn set_or_get_hospital_bed_count(
        win: &dyn WinInterface,
        id: u32,
        set: bool,
        occ: Option<&Rc<dyn OccupantInterface>>,
    ) -> bool {
        Self::set_or_get_school_desk_count(win, id, set, occ)
    }

    /// Returns the patient count from the hospital query data.
    pub fn set_or_get_hospital_patient_count(
        win: &dyn WinInterface,
        id: u32,
        set: bool,
        occ: Option<&Rc<dyn OccupantInterface>>,
    ) -> bool {
        Self::query_data_count_12(win, id, set, occ, true)
    }

    /// Net trash this month is `(i64)((float)(i64)GetGarbageLandfilledPrevMonth * GetGarbageScalingFactor)`, based on last month's landfilled garbage.
    pub fn set_or_get_landfill_net_trash_this_month(
        win: &dyn WinInterface,
        id: u32,
        set: bool,
        _x: i32,
        _z: i32,
    ) -> bool {
        if !set {
            return true;
        }
        let ps = ctx().pollution_sim();
        let t = ps.get_garbage_landfilled_prev_month().cast_signed().to_f32_lossy();
        let s = ps.get_garbage_scaling_factor();
        Self::set_static_control_numeric(Some(win), id, scaled_count_12(t, s).trunc::<u32>())
    }

    /// Returns the percent capacity as used times 100, divided by capacity, computed as u32; 0 otherwise.
    pub fn set_or_get_incinerator_percent_capacity(
        win: &dyn WinInterface,
        id: u32,
        set: bool,
        occ: Option<&Rc<dyn OccupantInterface>>,
    ) -> bool {
        if !set {
            return true;
        }
        let ps = ctx().pollution_sim();
        let (mut used, mut cap) = (0u32, 0u32);
        ps.get_incinerator_used_capacity(occ, &mut used);
        ps.get_incinerator_current_capacity(occ, &mut cap);
        let v = percent_u32_12(used, cap);
        Self::set_static_control_numeric_percent(Some(win), id, v)
    }

    /// The burned garbage (`GetIncineratorUsedCapacity` or `GetWasteToEnergyUsedCapacity`) times the
    /// `GetGarbageScalingFactor`: `(i64)(scale * (float)(u64)used)`.
    fn trash_burned_12(win: &dyn WinInterface, id: u32, occ: Option<&Rc<dyn OccupantInterface>>, wte: bool) -> bool {
        let ps = ctx().pollution_sim();
        let mut used = 0u32;
        if wte {
            ps.get_waste_to_energy_used_capacity(occ, &mut used);
        } else {
            ps.get_incinerator_used_capacity(occ, &mut used);
        }
        let f = u64::from(used).to_f32_lossy();
        let s = ps.get_garbage_scaling_factor();
        Self::set_static_control_numeric(Some(win), id, scaled_count_12(f, s).trunc::<u32>())
    }

    pub fn set_or_get_incinerator_trash_incinerated(
        win: &dyn WinInterface,
        id: u32,
        set: bool,
        occ: Option<&Rc<dyn OccupantInterface>>,
    ) -> bool {
        if !set {
            return true;
        }
        Self::trash_burned_12(win, id, occ, false)
    }

    /// Returns the first signed 32-bit value of the pollution property.
    pub fn set_or_get_air_pollution_volume(
        win: &dyn WinInterface,
        id: u32,
        set: bool,
        occ: Option<&Rc<dyn OccupantInterface>>,
    ) -> bool {
        if !set {
            return true;
        }
        let occ = occ.expect("cISC4Occupant* (the original does not test)");
        let Some(v) = occupant_sint32_property_12(&**occ, PROP_POLLUTION_AT_CENTER) else { return false };
        Self::set_static_control_numeric(Some(win), id, v[0].cast_unsigned())
    }

    /// Computes the fraction recycled out of the amount produced this month (0 when nothing is produced),
    /// divided by the current capacity when that capacity is above `kPercentageZero`.
    /// The fraction is capped at 1.0 (NaN passes through) and then multiplied by 100.0.
    pub fn set_or_get_recycling_center_percent_capacity(
        win: &dyn WinInterface,
        id: u32,
        set: bool,
        occ: Option<&Rc<dyn OccupantInterface>>,
    ) -> bool {
        if !set {
            return true;
        }
        let ps = ctx().pollution_sim();
        let produced = ps.get_garbage_produced_prev_month().cast_signed();
        let recycled = ps.get_garbage_recycled_prev_month().cast_signed();
        let mut cap = Percentage::default();
        ps.get_recycling_center_current_capacity(occ, &mut cap);
        let v = recycling_percent_12(produced, recycled, percentage_f32_09b(cap));
        Self::set_static_control_numeric_percent(Some(win), id, v.trunc::<u32>())
    }

    /// Returns `(i64)(scale * (float)(i64)recycled) / centers` using integer division, or 0 when there are no centers.
    pub fn set_or_get_recycling_center_trash_recycled(
        win: &dyn WinInterface,
        id: u32,
        set: bool,
        _occ: Option<&Rc<dyn OccupantInterface>>,
    ) -> bool {
        if !set {
            return true;
        }
        let ps = ctx().pollution_sim();
        let recycled = ps.get_garbage_recycled_prev_month().cast_signed();
        let s = ps.get_garbage_scaling_factor();
        let n = ps.get_recycling_center_count();
        let v = recycling_trash_12(recycled, s, n);
        Self::set_static_control_numeric(Some(win), id, v.trunc::<u32>())
    }

    /// Gets the occupant's power produced from the power sim, as (first, second).
    fn power_produced_12(occ: Option<&Rc<dyn OccupantInterface>>) -> (u32, u32) {
        let (mut a, mut b) = (0u32, 0u32);
        ctx().power_sim().get_occupant_power_produced(occ, &mut a, &mut b);
        (a, b)
    }

    /// Returns `second * 100 / first` as u32, or 0.
    pub fn set_or_get_power_plant_percent_capacity(
        win: &dyn WinInterface,
        id: u32,
        set: bool,
        occ: Option<&Rc<dyn OccupantInterface>>,
    ) -> bool {
        if !set {
            return true;
        }
        let (a, b) = Self::power_produced_12(occ);
        let v = percent_u32_12(b, a);
        Self::set_static_control_numeric_percent(Some(win), id, v)
    }

    /// Returns the maximum power produced; always returns true.
    pub fn set_or_get_waste_to_energy_max_power_output_capacity(
        win: &dyn WinInterface,
        id: u32,
        set: bool,
        occ: Option<&Rc<dyn OccupantInterface>>,
    ) -> bool {
        if !set {
            return true;
        }
        let mut m = 0u32;
        ctx().power_sim().get_occupant_max_power_produced(occ, &mut m);
        Self::set_static_control_numeric(Some(win), id, m);
        true
    }

    /// Same behaviour as the waste-to-energy variant.
    pub fn set_or_get_power_plant_max_power_output_capacity(
        win: &dyn WinInterface,
        id: u32,
        set: bool,
        occ: Option<&Rc<dyn OccupantInterface>>,
    ) -> bool {
        Self::set_or_get_waste_to_energy_max_power_output_capacity(win, id, set, occ)
    }

    /// Reports the first of the two values returned by `GetOccupantPowerProduced`.
    pub fn set_or_get_power_plant_current_power_output_capacity(
        win: &dyn WinInterface,
        id: u32,
        set: bool,
        occ: Option<&Rc<dyn OccupantInterface>>,
    ) -> bool {
        if !set {
            return true;
        }
        Self::set_static_control_numeric(Some(win), id, Self::power_produced_12(occ).0)
    }

    /// Reports the second of the two values returned by `GetOccupantPowerProduced`.
    pub fn set_or_get_power_plant_power_used(
        win: &dyn WinInterface,
        id: u32,
        set: bool,
        occ: Option<&Rc<dyn OccupantInterface>>,
    ) -> bool {
        if !set {
            return true;
        }
        Self::set_static_control_numeric(Some(win), id, Self::power_produced_12(occ).1)
    }

    /// Returns 0.0 when the first value is zero. Otherwise returns `GetMonthlyPowerGenerationCost` divided by that first value, as a double in simoleons with cents.
    pub fn set_or_get_power_plant_cost_per_unit(
        win: &dyn WinInterface,
        id: u32,
        set: bool,
        occ: Option<&Rc<dyn OccupantInterface>>,
    ) -> bool {
        if !set {
            return true;
        }
        let (a, _) = Self::power_produced_12(occ);
        let v = if a == 0 {
            0.0
        } else {
            let mut c = 0i64;
            ctx().power_sim().get_monthly_power_generation_cost(occ, &mut c);
            cost_per_unit_12(c, a)
        };
        Self::set_static_control_simoleons_float(Some(win), id, v)
    }

    /// Reports the trash incinerated, taken from `GetWasteToEnergyUsedCapacity` via `IncineratorTrash`.
    pub fn set_or_get_waste_to_energy_trash_incinerated(
        win: &dyn WinInterface,
        id: u32,
        set: bool,
        occ: Option<&Rc<dyn OccupantInterface>>,
    ) -> bool {
        if !set {
            return true;
        }
        Self::trash_burned_12(win, id, occ, true)
    }

    /// Returns `(i64)(GetCurrentPlantConditionPercent * 100.0f)`.
    pub fn set_or_get_waste_to_energy_percent_condition(
        win: &dyn WinInterface,
        id: u32,
        set: bool,
        occ: Option<&Rc<dyn OccupantInterface>>,
    ) -> bool {
        if !set {
            return true;
        }
        let c = ctx().power_sim().get_current_plant_condition_percent(occ);
        Self::set_static_control_numeric_percent(Some(win), id, pct100_12(c).trunc::<u32>())
    }

    /// Same behaviour as the waste-to-energy variant.
    pub fn set_or_get_power_plant_percent_condition(
        win: &dyn WinInterface,
        id: u32,
        set: bool,
        occ: Option<&Rc<dyn OccupantInterface>>,
    ) -> bool {
        Self::set_or_get_waste_to_energy_percent_condition(win, id, set, occ)
    }

    /// Gets the water producer info from the plumbing sim, with outputs 1, 2 and 5.
    fn water_info_12(occ: Option<&Rc<dyn OccupantInterface>>) -> (bool, u32, u32, u32) {
        let (mut a, mut b, mut e) = (0u32, 0u32, 0u32);
        let ok =
            ctx().plumbing_sim().get_water_producer_info(occ, Some(&mut a), Some(&mut b), None, None, Some(&mut e));
        (ok, a, b, e)
    }

    /// Uses `GetWaterProducerInfo` and returns false if it fails. Otherwise returns the fifth output times 100 divided by the first output, as a u32, or 0 if that is not possible.
    pub fn set_or_get_water_building_usage_percent(
        win: &dyn WinInterface,
        id: u32,
        set: bool,
        occ: Option<&Rc<dyn OccupantInterface>>,
    ) -> bool {
        if !set {
            return true;
        }
        let (ok, a, _, e) = Self::water_info_12(occ);
        if !ok {
            return false;
        }
        let v = percent_u32_12(e, a);
        Self::set_static_control_numeric_percent(Some(win), id, v)
    }

    /// Reports the second output of `GetWaterProducerInfo`.
    pub fn set_or_get_water_building_max_capacity(
        win: &dyn WinInterface,
        id: u32,
        set: bool,
        occ: Option<&Rc<dyn OccupantInterface>>,
    ) -> bool {
        if !set {
            return true;
        }
        let (ok, _, b, _) = Self::water_info_12(occ);
        if !ok {
            return false;
        }
        Self::set_static_control_numeric(Some(win), id, b)
    }

    /// Reports the first output of `GetWaterProducerInfo`.
    pub fn set_or_get_water_building_current_capacity(
        win: &dyn WinInterface,
        id: u32,
        set: bool,
        occ: Option<&Rc<dyn OccupantInterface>>,
    ) -> bool {
        if !set {
            return true;
        }
        let (ok, a, _, _) = Self::water_info_12(occ);
        if !ok {
            return false;
        }
        Self::set_static_control_numeric(Some(win), id, a)
    }

    /// Reports the fifth output of `GetWaterProducerInfo`.
    pub fn set_or_get_water_building_water_used(
        win: &dyn WinInterface,
        id: u32,
        set: bool,
        occ: Option<&Rc<dyn OccupantInterface>>,
    ) -> bool {
        if !set {
            return true;
        }
        let (ok, _, _, e) = Self::water_info_12(occ);
        if !ok {
            return false;
        }
        Self::set_static_control_numeric(Some(win), id, e)
    }

    /// Requires both the first output of `GetWaterProducerInfo` and `GetOccupantMonthlyUpkeepCost`. Returns cost divided by first as doubles, with cents, or 0.0 without production.
    pub fn set_or_get_water_building_cost_per_unit(
        win: &dyn WinInterface,
        id: u32,
        set: bool,
        occ: Option<&Rc<dyn OccupantInterface>>,
    ) -> bool {
        if !set {
            return true;
        }
        let ps = ctx().plumbing_sim();
        let mut a = 0u32;
        if !ps.get_water_producer_info(occ, Some(&mut a), None, None, None, None) {
            return false;
        }
        let mut c = 0i64;
        if !ps.get_occupant_monthly_upkeep_cost(occ, &mut c) {
            return false;
        }
        let v = if a == 0 { 0.0 } else { cost_per_unit_12(c, a) };
        Self::set_static_control_simoleons_float(Some(win), id, v)
    }

    /// Returns `GetWaterProducerConditionPercent` times 100.0f, or 0.
    pub fn set_or_get_water_building_percent_condition(
        win: &dyn WinInterface,
        id: u32,
        set: bool,
        occ: Option<&Rc<dyn OccupantInterface>>,
    ) -> bool {
        if !set {
            return true;
        }
        let mut p = Percentage::default();
        let ok = ctx().plumbing_sim().get_water_producer_condition_percent(occ, &mut p);
        let v = if ok { pct100_12(percentage_f32_09b(p)) } else { 0 };
        Self::set_static_control_numeric_percent(Some(win), id, v.trunc::<u32>())
    }

    /// Returns `(i64)((float)actual usage / (float)max capacity * 100.0f)`, or 0.
    pub fn set_or_get_transit_station_usage_percent(
        win: &dyn WinInterface,
        id: u32,
        set: bool,
        occ: Option<&Rc<dyn OccupantInterface>>,
    ) -> bool {
        if !set {
            return true;
        }
        let (ok, q) = transit_query_12(occ);
        let v = transit_usage_12(ok, q.int_4, q.int_c);
        Self::set_static_control_numeric_percent(Some(win), id, v.trunc::<u32>())
    }

    /// Returns false without data. Otherwise returns the maintenance cost as a u32 in simoleons.
    pub fn set_or_get_transit_station_maintenance_cost(
        win: &dyn WinInterface,
        id: u32,
        set: bool,
        occ: Option<&Rc<dyn OccupantInterface>>,
    ) -> bool {
        if !set {
            return true;
        }
        let (ok, q) = transit_query_12(occ);
        ok && Self::set_static_control_simoleons(Some(win), id, i64::from(q.cost.cast_unsigned()))
    }

    /// Reports the actual usage field.
    pub fn set_or_get_transit_station_actual_usage(
        win: &dyn WinInterface,
        id: u32,
        set: bool,
        occ: Option<&Rc<dyn OccupantInterface>>,
    ) -> bool {
        if !set {
            return true;
        }
        let (ok, q) = transit_query_12(occ);
        ok && Self::set_static_control_numeric(Some(win), id, q.int_c.cast_unsigned())
    }

    /// Reports the max capacity field.
    pub fn set_or_get_transit_station_max_capacity(
        win: &dyn WinInterface,
        id: u32,
        set: bool,
        occ: Option<&Rc<dyn OccupantInterface>>,
    ) -> bool {
        if !set {
            return true;
        }
        let (ok, q) = transit_query_12(occ);
        ok && Self::set_static_control_numeric(Some(win), id, q.int_4.cast_unsigned())
    }

    /// Returns `GetFundingPercentage` of the department 0xc921ceeb times 100.0f, or 0 without it.
    pub fn set_or_get_transit_station_global_funding(
        win: &dyn WinInterface,
        id: u32,
        set: bool,
        _occ: Option<&Rc<dyn OccupantInterface>>,
    ) -> bool {
        if !set {
            return true;
        }
        let d = ctx().budget_sim().get_department_budget(BUDGET_DEPARTMENT_TRANSIT);
        let v = match d {
            Some(d) => pct100_12(percentage_f32_09b(d.get_funding_percentage())),
            None => 0,
        };
        Self::set_static_control_numeric_percent(Some(win), id, v.trunc::<u32>())
    }

    /// The milestone budget item (purpose 0xaa59670c) of the occupant; the result is ignored.
    fn landmark_budget_item_12(occ: Option<&Rc<dyn OccupantInterface>>) -> BudgetSimulator_BudgetItem {
        let occ = occ.expect("cISC4Occupant* (the original does not test)");
        let mut item = BudgetSimulator_BudgetItem::default();
        ctx().budget_sim().get_budget_item_for_purpose(
            occ.as_property_holder().as_ref(),
            BUDGET_PURPOSE_LANDMARK,
            &mut item,
        );
        item
    }

    /// Reports the landmark item's cost in simoleons.
    pub fn set_or_get_landmark_funding(
        win: &dyn WinInterface,
        id: u32,
        set: bool,
        occ: Option<&Rc<dyn OccupantInterface>>,
    ) -> bool {
        if !set {
            return true;
        }
        let item = Self::landmark_budget_item_12(occ);
        Self::set_static_control_simoleons(Some(win), id, item.cost)
    }

    /// Computes `(i64)((float)cost * GetFundingPercentage)` using the funding of the item's department.
    pub fn set_or_get_landmark_maintenance(
        win: &dyn WinInterface,
        id: u32,
        set: bool,
        occ: Option<&Rc<dyn OccupantInterface>>,
    ) -> bool {
        if !set {
            return true;
        }
        let item = Self::landmark_budget_item_12(occ);
        let d = ctx().budget_sim().get_department_budget(item.department_id);
        let p =
            percentage_f32_09b(d.expect("GetDepartmentBudget (the original does not test)").get_funding_percentage());
        Self::set_static_control_simoleons(Some(win), id, landmark_maintenance_12(item.cost, p))
    }

    /// Reads the u8 congestion value of the city cell via `GetCellValue` and returns `(i64)((float)v / 255.0f * 100.0f)`.
    pub fn set_or_get_neighbor_connection_congestion(
        win: &dyn WinInterface,
        id: u32,
        set: bool,
        x: i32,
        z: i32,
        _ty: NeighborsSimulator_ConnectionType,
    ) -> bool {
        if !set {
            return true;
        }
        let city = ctx().city();
        let mx = city.cell_count_x().wrapping_sub(1);
        let mz = city.cell_count_z().wrapping_sub(1);
        let (cx, cz) = congestion_cell_12(x, z, mx, mz);
        let map = ctx().traffic_sim().get_congestion_map();
        let v = map.expect("GetCongestionMap (the original does not test)").get_cell_value(cx, cz);
        Self::set_static_control_numeric_percent(Some(win), id, congestion_percent_12(v).trunc::<u32>())
    }

    /// Always returns true on get. Uses the first deal matching `CheckFlagsAnd(2)` and returns `(i64)((float)GetAmount * scale)`. Without a city, a commodity outside 1..3, or a deal, the text is empty.
    pub fn set_or_get_neighbor_connection_deal_commodity_amount(
        win: &dyn WinInterface,
        id: u32,
        set: bool,
        x: i32,
        z: i32,
        ty: NeighborsSimulator_ConnectionType,
        scale: f32,
    ) -> bool {
        if !set {
            return true;
        }
        if let Some(city) = Self::find_city_on_other_side_of_connection(ty, x, z)
            && let Some((list, _, _)) = neighbor_deals_09b(ty, &city)
            && let Some(d) = list.iter().find(|d| d.check_flags_and(2))
        {
            let v = commodity_amount_12(d.get_amount(), scale);
            return Self::set_static_control_numeric(Some(win), id, v.trunc::<u32>());
        }
        Self::set_static_control_text(Some(win), id, "")
    }

    /// Returns `GetCost` of the first agreement matching `CheckFlagsAnd(2)`, or 0 simoleons without one.
    pub fn set_or_get_neighbor_connection_deal_value(
        win: &dyn WinInterface,
        id: u32,
        set: bool,
        x: i32,
        z: i32,
        ty: NeighborsSimulator_ConnectionType,
    ) -> bool {
        if !set {
            return true;
        }
        if let Some(city) = Self::find_city_on_other_side_of_connection(ty, x, z)
            && let Some((list, _, _)) = neighbor_deals_09b(ty, &city)
            && let Some(d) = list.iter().find(|d| d.check_flags_and(2))
        {
            return Self::set_static_control_simoleons(Some(win), id, d.get_cost());
        }
        Self::set_static_control_simoleons(Some(win), id, 0)
    }

    /// Finds the occupant's lot and its centre cell, then calls `FindBestDeveloper`. Loads the string table entry `table[grade]` into `s`. Without a resource, the string is left unchanged.
    pub fn get_subjective_occupant_rating_string(
        occ: Option<&Rc<dyn OccupantInterface>>,
        rating: fn(&::av_sim::growth_developer::GrowthDeveloper, i32, i32, &mut i32) -> i32,
        table: &[u32],
        s: &mut EngineString,
    ) {
        let Some(lot) = ctx().lot_manager().get_occupant_lot(occ) else { return };
        let mut c = [0f32; 3];
        lot.get_center(&mut c);
        let (mut x, mut z) = (0i32, 0i32);
        ctx().city().position_to_cell(c[0], c[2], &mut x, &mut z);
        let Some(dev) = Self::find_best_developer(&*lot) else { return };
        let mut out = 0i32;
        let r = rating(&concrete_developer(&dev), x, z, &mut out).cast_unsigned();
        if let Some(t) = crate::app_statics::load_string(R9_TEXT_GROUP, table[r as usize]) {
            set_text(s, &t);
        }
    }

    /// Formats `GetCurrentOccupancyValue` and `GetOccupantCapacity` as "%d/%d". Always returns true.
    pub fn set_or_get_rci_building_current_occupancy(
        win: &dyn WinInterface,
        id: u32,
        set: bool,
        occ: Option<&Rc<dyn OccupantInterface>>,
    ) -> bool {
        let Some(o) = occ else { return true };
        if !set {
            return true;
        }
        let cur = Self::get_current_occupancy_value(&**o);
        let cap = Self::get_occupant_capacity(&**o);
        Self::set_static_control_text(Some(win), id, &format!("{}/{}", cur, cap.cast_signed()));
        true
    }

    /// Returns `(i64)((float)current * 100.0f / (float)capacity)`, with the u32 widened to 64 bits. Always returns true.
    pub fn set_or_get_commercial_service_building_customers(
        win: &dyn WinInterface,
        id: u32,
        set: bool,
        occ: Option<&Rc<dyn OccupantInterface>>,
    ) -> bool {
        let Some(o) = occ else { return true };
        if !set {
            return true;
        }
        let cur = Self::get_current_occupancy_value(&**o).cast_unsigned();
        let cap = Self::get_occupant_capacity(&**o);
        Self::set_static_control_numeric(Some(win), id, customers_percent_12(cur, cap).trunc::<u32>());
        true
    }

    /// Same behaviour as the water building efficiency handler.
    pub fn set_or_get_water_treatment_plant_efficiency(
        win: &dyn WinInterface,
        id: u32,
        set: bool,
        occ: Option<&Rc<dyn OccupantInterface>>,
    ) -> bool {
        Self::set_or_get_water_building_efficiency(win, id, set, occ)
    }
}

impl QueryDialogWinProc {
    /// Only handles messages of type 3 sent to this window itself. Message 0x287259f6 with code <= 1 closes the dialog and returns true. Message 0x887113a3 (slider `p2`) writes `(i64)((double)value / 100.0 * money)` to the text of the control whose ID is plus 0x100. Money is the slider's parameter 0x2aa6e8ad, or 0.0 without it. The get function selected by 0x6a8cc9d6 runs with the slider's ID and the occupant. IDs of 0x0ab3f6db with bit 12 run the set functions of the function table. Returns false.
    pub fn do_win_proc_message_impl(&self, win: &dyn WinInterface, msg: &av_win::message::Message) -> bool {
        let Some(own) = self.win.borrow().clone() else { return false };
        if Rc::as_ptr(&own).cast::<()>() != std::ptr::from_ref::<dyn WinInterface>(win).cast::<()>()
            || msg.msg_type != 3
        {
            return false;
        }
        if msg.p1 == MSG_QUERY_DIALOG_END {
            let code = msg.p2.trunc::<u32>();
            if code <= 1 {
                self.end_dialog(code);
                return true;
            }
            return false;
        }
        if msg.p1 != MSG_QUERY_DIALOG_SLIDER {
            return false;
        }
        let id = msg.p2.trunc::<u32>();
        let Some(c) = win.get_child_as_recursive(id, IID_IGZ_WIN_SLIDER) else { return false };
        let value = with_slider_12(&c, av_win::controls::slider::WinSliderInterface::get_value);
        let money = match c.get_param(PARAM_SLIDER_MONEY) {
            Some(v) => v.borrow().as_i64().unwrap_or(0).to_f64_lossy(),
            None => 0.0,
        };
        ViewInputControlQuery::set_static_control_simoleons(
            Some(win),
            id.wrapping_add(0x100),
            dialog_money_12(value, money),
        );
        if let Some(v) = c.get_param(PARAM_SLIDER_FUNCTION) {
            let p = match &*v.borrow() {
                framework::variant::VariantValue::VoidPtr(p) => *p,
                _ => 0,
            };
            if let Some(occ) = self.occupant.borrow().clone() {
                assert!(p != 0, "null function in parameter 0x6a8cc9d6 (the original calls the null)");
                let f = SliderFunction::from_handle(p).expect("unknown slider function handle").function();
                f(win, c.get_id(), false, Some(&occ));
            }
        }
        let Some(v) = c.get_param(PARAM_SLIDER_IDS) else { return false };
        let ids = match &*v.borrow() {
            framework::variant::VariantValue::ArrayUint32(a) => a.clone(),
            _ => Vec::new(),
        };
        for &cid in &ids {
            if (cid >> 8) & 0x10 == 0 {
                continue;
            }
            let Some(occ) = self.occupant.borrow().clone() else { continue };
            let idx = cid & 0xfff;
            if idx > 126 {
                continue;
            }
            if let Some(f) = control_value_function(idx) {
                f(win, cid, true, Some(&occ));
            }
        }
        false
    }
}

#[cfg(test)]
mod tests_set_or_get_values;

/// Default terrain summary title.
pub const TERRAIN_SUMMARY_TITLE: u32 = 0x6a5b_bca6;
/// Maps each zone type to whether it replaces the title and which text it uses. Zones 0 and 15 change the title. Zones 1 through 14 set only the text. Zone values above 15 (compared unsigned, so negative values too) change nothing.
pub const TERRAIN_SUMMARY_ZONE_TEXTS: [(bool, u32); 16] = [
    (true, 0xaa5b_bde4),
    (false, 0x0a5b_bdef),
    (false, 0xaa5b_be08),
    (false, 0x8a5b_be12),
    (false, 0x6a5b_be1f),
    (false, 0x6a5b_be29),
    (false, 0xaa5b_be33),
    (false, 0x0a5b_be3c),
    (false, 0xca5b_be4a),
    (false, 0x0a5b_be51),
    (false, 0x6a5b_be61),
    (false, 0xaa5b_be69),
    (false, 0x2a5b_be6f),
    (false, 0xca5b_be78),
    (false, 0x2a5b_be80),
    (true, 0x2a5b_be85),
];

impl ViewInputControlQuery {
    /// Works out the cell at the last position. If that cell has water, returns without changing the outputs. Otherwise sets the default title and the zone's text (`TERRAIN_SUMMARY_ZONE_TEXTS`). If the cell holds an existing lot, appends its headlines from `GetLotHeadlines` to the text, in reverse order, at most 3, with a newline first if the text is not empty.
    pub fn get_terrain_summary_info(&self, title: &mut EngineString, text: &mut EngineString) {
        self.get_terrain_summary_info_with(title, text, Self::get_lot_headlines);
    }

    /// Test-only variant: the headlines lookup is replaced by a supplied multimap, the same one the test harness builds.
    pub fn get_terrain_summary_info_with(
        &self,
        title: &mut EngineString,
        text: &mut EngineString,
        headlines: impl FnOnce(&Rc<dyn LotInterface>, &mut LotHeadlines),
    ) {
        let p = self.last_pos();
        let (mut x, mut z) = (0i32, 0i32);
        ctx().city().position_to_cell(p[0], p[2], &mut x, &mut z);
        let terrain = ctx().city().get_terrain().expect("GetTerrain (the original does not test)");
        if terrain.cell_has_water(x.cast_unsigned(), z.cast_unsigned()) {
            return;
        }
        let zone = ctx().zone_manager().get_zone_type(x, z);
        set_text(title, &sl_text_09b(R9_TEXT_GROUP, TERRAIN_SUMMARY_TITLE));
        if let Some(&(to_title, id)) = TERRAIN_SUMMARY_ZONE_TEXTS.get(zone.cast_unsigned() as usize) {
            let t = sl_text_09b(R9_TEXT_GROUP, id);
            set_text(if to_title { &mut *title } else { &mut *text }, &t);
        }
        let Some(lot) = ctx().lot_manager().get_lot(x, z, false) else {
            return;
        };
        let mut m = LotHeadlines::new();
        headlines(&lot, &mut m);
        join_building_headlines(&m, text);
    }
}

// =============================================================================================
// Ficha R-O0-21c: WriteDetailedDebugInfo.
// =============================================================================================

/// Maps each network type 0..12 to its connection type.
pub const DETAILED_CONNECTION_TYPE: [u32; 13] = [2, 1, 3, 0, 5, 0, 8, 6, 7, 11, 0, 10, 12];
/// The network types listed in "| Network: " (`7127ul >> i & 1`, 0x1BD7): 3, 5 and 10 are left out.
pub const DETAILED_NETWORK_MASK: u32 = 0x1bd7;
/// The thirteen network names, indexed by network type.
pub const DETAILED_NETWORK_NAMES: [&str; 13] = [
    "Road",
    "Rail",
    "Highway",
    "Street",
    "Pipe",
    "Power Line",
    "Avenue",
    "Subway",
    "Light Rail",
    "Monorail",
    "One-Way Road",
    "Dirt Road",
    "Ground Highway",
];
/// Occupant type of `GetFirstOccupantByStandardCityCell` of the lot under construction (`0x96e763c`).
const CONSTRUCTION_OCCUPANT_TYPE_21C: u32 = 0x096e_763c;
/// The interface lookup of the network occupant in `WriteDetailedDebugInfo` (the same as av_sim lot.rs).
#[allow(dead_code, reason = "kept to document the value; Avenue resolves it through its own types")]
const IID_NETWORK_OCCUPANT_QI_21C: u32 = 0xa821_ef94;

/// Names a lot state as returned by `GetState`: states 0 to 6 have names, and any other state gives an empty string.
pub fn detailed_lot_state_name(state: u32) -> &'static str {
    match state {
        0 => "created",
        1 => "empty",
        2 => "constructing",
        3 => "occupied",
        4 => "vacant",
        5 => "destructing",
        6 => "destroyed",
        _ => "",
    }
}

/// Condition suffix (`GetCondition`, slot 35), appended only in states 3 and 4.
pub fn detailed_lot_condition_suffix(cond: u32) -> &'static str {
    match cond {
        0 => " new",
        1 => " unpowered",
        2 => " distressed1",
        3 => " distressed2",
        4 => " abandoned",
        5 => " scorched1",
        6 => " scorched2",
        _ => "",
    }
}

/// Facade (`GetFacing`, slot 23): 0..3, otherwise "".
pub fn detailed_facing_name(f: i32) -> &'static str {
    match f {
        0 => "north",
        1 => "east",
        2 => "south",
        3 => "west",
        _ => "",
    }
}

/// Wealth of the former occupants (`GetOccupantWealth`, slot 41), default "unknown".
pub fn detailed_former_wealth_name(w: u32) -> &'static str {
    match w {
        1 => "low",
        2 => "medium",
        3 => "high",
        _ => "unknown",
    }
}

/// Reason for leaving (`GetVacateReason`, slot 45), default "unknown cause".
pub fn detailed_vacate_reason_name(r: i32) -> &'static str {
    match r {
        1 => "low desirability",
        2 => "lack of power",
        3 => "lack of water",
        4 => "terrible commute",
        5 => "kicked out",
        6 => "negative demand",
        _ => "unknown cause",
    }
}

/// Stage of the construction occupant, as an unsigned value; default "error".
pub fn detailed_construction_stage_name(stage: u32) -> &'static str {
    match stage {
        0 => "Build Base",
        1 => "Build Scaffold",
        2 => "Construct Building",
        3 => "Remove Scaffold",
        4 => "Shutdown",
        _ => "error",
    }
}

/// `GetLandValueType` (spLandValueSim slot 5): 1 "Low", 2 "Medium", 3 "High", otherwise "".
pub fn detailed_land_value_type_name(t: i32) -> &'static str {
    match t {
        1 => "Low",
        2 => "Medium",
        3 => "High",
        _ => "",
    }
}

/// Opens the file as a binary stream with no byte swapping and no flush on each write. Any existing content is truncated. A relative name is resolved against the application's folder.
fn open_query_file_stream(name: &str) -> Rc<dyn OStream> {
    OFStreamIface::new(framework::stream::OutputFileStream::new(
        name,
        true,
        false,
        false,
        false,
        &av_base::framework::app_bundle_path,
    ))
}

/// Wraps the file stream as the output-stream interface. The trait is defined in the av_iface crate, which the framework does not depend on. The second field holds the stream's user data. The numeric setters write binary values. The text path is unreachable here because [`open_query_file_stream`] always opens in binary mode, so a text stream would also write through the same `SetVoid`. The third field is a `Weak` reference to the wrapper's own `Rc`, which the interface lookup faces hand out.
pub(crate) struct OFStreamIface(
    framework::stream::OutputFileStream,
    RefCell<Option<Rc<dyn VariantInterface>>>,
    std::rc::Weak<OFStreamIface>,
);

impl OFStreamIface {
    pub(crate) fn new(s: framework::stream::OutputFileStream) -> Rc<Self> {
        Rc::new_cyclic(|me| OFStreamIface(s, RefCell::new(None), me.clone()))
    }

    /// Shared body of the binary numeric setters. When the swap flag is 0, the bytes are swapped. Then the N bytes of the value are written via `SetVoid`.
    fn put(&self, le: &[u8]) -> bool {
        debug_assert!(self.0.binary, "cRZTextOStream::Set*: the query only opens binary");
        if self.0.swap {
            self.0.set_void(le)
        } else {
            let mut be = le.to_vec();
            be.reverse();
            self.0.set_void(&be)
        }
    }
}

impl Object for OFStreamIface {
    // Querying interface id 0xc51b11cb or 1 returns this object with a reference added, following the legacy `query_interface` path.
    framework::interfaces! { OFStreamIface {
        dyn OStream => |o| o.2.upgrade().map(|m| m as Rc<dyn OStream>),
        dyn Object => |o| o.2.upgrade().map(|m| m as Rc<dyn Object>),
    } }
}

impl OStream for OFStreamIface {
    /// Flushes the stream.
    fn flush(&self) {
        self.0.flush();
    }
    fn set_sint8(&self, sint8: i8) -> bool {
        self.0.set_void(&[sint8.cast_unsigned()])
    }
    fn set_uint8(&self, uint8: u8) -> bool {
        self.0.set_void(&[uint8])
    }
    fn set_sint16(&self, sint16: i16) -> bool {
        self.put(&sint16.to_le_bytes())
    }
    fn set_uint16(&self, uint16: u16) -> bool {
        self.put(&uint16.to_le_bytes())
    }
    fn set_sint32(&self, sint32: i32) -> bool {
        self.put(&sint32.to_le_bytes())
    }
    fn set_uint32(&self, uint32: u32) -> bool {
        self.put(&uint32.to_le_bytes())
    }
    fn set_sint64(&self, sint64: i64) -> bool {
        self.put(&sint64.to_le_bytes())
    }
    fn set_uint64(&self, uint64: u64) -> bool {
        self.put(&uint64.to_le_bytes())
    }
    /// With the stream's byte-swap flag clear, the value is truncated to an integer, its 4 low bytes are swapped, and the result is converted back to float. The float's bits are not swapped, so this is not a true byte swap.
    fn set_float32(&self, float32: f32) -> bool {
        debug_assert!(self.0.binary, "cRZTextOStream::SetFloat32: the query only opens binary");
        let v = if self.0.swap {
            float32
        } else {
            // cvttss2si %xmm0, %rax: NaN and values outside [-2^63, 2^63) give 0x8000000000000000.
            let i = if float32.is_nan() || float32 >= 9.223372e18f32 || float32 < -9.223372e18f32 {
                i64::MIN
            } else {
                float32.trunc_sat::<i64>()
            };
            // bswapl %eax zeroes the high half; cvtsi2ss %rax converts the u32 as a positive i64.
            i64::from((i.trunc::<u32>()).swap_bytes()).to_f32_lossy()
        };
        self.0.set_void(&v.to_le_bytes())
    }
    /// When the stream does not swap bytes, the 8 bytes of the double are swapped.
    fn set_float64(&self, float64: f64) -> bool {
        self.put(&float64.to_bits().to_le_bytes())
    }
    fn set_rz_char_str(&self, value: &std::ffi::CStr) -> u32 {
        u32::from(self.0.set_rz_char_str(value.to_bytes()))
    }
    /// Writes the string through the char-string setter after converting it with `ToChar`.
    fn set_gz_str(&self, string: &framework::string::EngineString) -> bool {
        self.0.set_rz_char_str(string.as_str().as_bytes())
    }
    /// Writes the serializable by calling its `Write` with this stream.
    fn set_gz_serializable(&self, serializable: &dyn Serializable) -> bool {
        serializable.write(self)
    }
    fn set_void(&self, value: &[u8]) -> bool {
        self.0.set_void(value)
    }
    fn get_error(&self) -> bool {
        self.0.get_error()
    }
    /// Does nothing for `None`. Otherwise stores a clone of the new user data as an `Rc` and releases the previous one.
    fn set_user_data(&self, variant: Option<&Rc<dyn VariantInterface>>) {
        let same = match (self.1.borrow().as_ref(), variant) {
            (Some(o), Some(n)) => Rc::ptr_eq(o, n),
            (None, None) => true,
            _ => false,
        };
        if same {
            return;
        }
        let old = self.1.replace(variant.cloned());
        drop(old);
    }
    /// Returns the stored user data without taking an extra reference; the returned `Rc` clone keeps it alive.
    fn get_user_data(&self) -> Option<Rc<dyn VariantInterface>> {
        self.1.borrow().clone()
    }
}

/// The concrete TractDeveloper of `GetTractDeveloper` (the original calls the non-virtual methods
/// GetLastSuccessfulBuild/GetLastFailedBuild directly on the pointer).
fn concrete_tract_developer_21c(td: &Rc<dyn TractDeveloperInterface>) -> Rc<::av_sim::tract_developer::TractDeveloper> {
    ::av_sim::tract_developer::TractDeveloper::concrete(td).expect("cSC4TractDeveloper concrete")
}

/// The record's developer, which the port keeps as an address in `fc[1..3]`: the one of
/// `types` whose `Rc` has that address. The port's `WriteBuildInfo` asks for the `Rc`.
fn record_developer_21c(
    rec: Option<&::av_sim::tract_developer::GrowthAttempt>,
    types: &[u32],
) -> Option<Rc<dyn GrowthDeveloperInterface>> {
    let rec = rec?;
    let addr = u64::from(rec.attempt_words_0c[1]) | u64::from(rec.attempt_words_0c[2]) << 32;
    let bds = ctx().try_building_development_sim()?;
    types
        .iter()
        .filter_map(|&t| bds.get_developer_by_type(BuildingDevelopmentSimulator_DeveloperType(t)))
        .find(|d| Rc::as_ptr(d).cast::<()>() as u64 == addr)
}

/// The final block of `WriteDetailedDebugInfo` by zone: the desirability equations, the last success
/// among the types and the last failure of each type, with the original's separators.
fn write_zone_growth_info_21c(
    td: &::av_sim::tract_developer::TractDeveloper,
    x: i32,
    z: i32,
    desirability: &[(&str, u32)],
    zone_letter: &str,
    failed: &[&str],
) {
    const SHORT: &str = "|----------------------------------------\n";
    const LONG: &str = "|-----------------------------------------------------------\n";
    let types: Vec<u32> = desirability.iter().map(|&(_, t)| t).collect();
    for (i, &(name, t)) in desirability.iter().enumerate() {
        query_debug_output("| \n");
        query_debug_output(&format!("| Desirability equation for {name}\n"));
        ViewInputControlQuery::write_desirability_equation(x, z, BuildingDevelopmentSimulator_DeveloperType(t));
        query_debug_output("| \n");
        query_debug_output(if i + 1 == desirability.len() { LONG } else { SHORT });
    }
    query_debug_output("| \n");
    query_debug_output(&format!("| Last successful {zone_letter} build\n"));
    let list: Vec<BuildingDevelopmentSimulator_DeveloperType> =
        types.iter().map(|&t| BuildingDevelopmentSimulator_DeveloperType(t)).collect();
    let rec = td.get_last_successful_build(x, z, &list);
    let dev = record_developer_21c(rec.as_ref(), &types);
    write_build_info(rec.as_ref(), dev.as_ref());
    query_debug_output("| \n");
    query_debug_output(LONG);
    for (i, (&name, &t)) in failed.iter().zip(types.iter()).enumerate() {
        query_debug_output("| \n");
        query_debug_output(&format!("| Last failed {name} build\n"));
        let rec = td.get_last_failed_build(x, z, BuildingDevelopmentSimulator_DeveloperType(t));
        let dev = record_developer_21c(rec.as_ref(), &[t]);
        write_build_info(rec.as_ref(), dev.as_ref());
        query_debug_output("| \n");
        query_debug_output(if i + 1 == failed.len() { LONG } else { SHORT });
    }
}

impl ViewInputControlQuery {
    /// Opens "Query.txt" as the debug output stream and writes everything known about the cell: the lot (position, size, facade, state, configuration, former occupants or the one under construction, jobs), the building, the zone, altitude, ground value, slope, power, water, landfill, networks with their neighbor connections, traffic, edge density matrices (types 0..9), and for R/C/I zones (1..9) the desirability equations and last growth attempts.
    /// Quirks kept: "Landfill use" prints the ratio with "%.0f%%" without multiplying by 100. Traffic in the edge density is truncated to u8, while the integers in the maps are not.
    /// At the end it flushes, clears the global output stream and closes the file.
    /// The growth record does not keep the developer pointer; the developer is found by its address instead ([`record_developer_21c`]).
    pub fn write_detailed_debug_info(x: i32, z: i32) {
        Self::write_detailed_debug_info_to(x, z, open_query_file_stream);
    }

    /// Same as the debug dump, but the output stream comes from `open`, so tests can supply a fake stream instead of a file.
    pub fn write_detailed_debug_info_to(x: i32, z: i32, open: impl FnOnce(&str) -> Rc<dyn OStream>) {
        let stream = open("Query.txt");
        GP_QUERY_OUTPUT_STREAM.with(|s| *s.borrow_mut() = Some(stream.clone()));
        let (mut px, mut pz) = (0.0f32, 0.0f32);
        ctx().city().cell_center_to_position(x, z, &mut px, &mut pz);
        let td_rc = ctx().building_development_sim().get_tract_developer();
        let mut date = EngineString::new();
        ctx().simulator().get_sim_date().expect("GetSimDate (the original does not test)").date_string(&mut date, 0);
        query_debug_output("\n");
        query_debug_output("|-----------------------------------------------------------\n");
        query_debug_output(&format!("| Query info for cell ({x}, {z}) on {}\n", date.as_str()));
        query_debug_output("|-----------------------------------------------------------\n");

        let mut min = [x, z];
        let mut max = [x, z];
        let lot = ctx().lot_manager().get_lot(x, z, false);
        if let Some(lot) = lot.as_ref() {
            let (mut lx, mut lz) = (0i32, 0i32);
            lot.get_location(&mut lx, &mut lz);
            let (mut sx, mut sz) = (0u8, 0u8);
            lot.get_size(&mut sx, &mut sz);
            let mut r = GridRect::<i32>::default();
            lot.get_bounding_rect(&mut r);
            min = [r.x1, r.y1];
            max = [r.x2, r.y2];
            let st = lot.get_state().0;
            let mut state = String::from(detailed_lot_state_name(st));
            if st == 3 || st == 4 {
                state.push_str(detailed_lot_condition_suffix(lot.get_condition().0));
            }
            let facing = detailed_facing_name(lot.get_facing());
            let mut config = EngineString::from_str("none");
            if let Some(cfg) = lot.get_lot_configuration() {
                let mut name = EngineString::new();
                cfg.get_name(&mut name);
                let id = cfg.get_id();
                config = EngineString::from_str(&format!("{}_{:08x}", name.as_str(), id.cast_unsigned()));
            }
            query_debug_output(&format!(
                "| Lot: ({lx}, {lz}) {sx}x{sz}, {facing}-facing, state: {state}, configuration: {}\n",
                config.as_str()
            ));
            if st == 2 {
                let mut occ: Option<Rc<dyn OccupantInterface>> = None;
                ctx().occupant_manager().get_first_occupant_by_standard_city_cell(
                    &mut occ,
                    x,
                    z,
                    CONSTRUCTION_OCCUPANT_TYPE_21C,
                );
                match occ {
                    None => query_debug_output("| Construction occupant not found\n"),
                    Some(o) => {
                        if let Some(c) = o.as_construction_occupant() {
                            let stage = (::av_lib::construction_occupant::ConstructionOccupant::concrete(&c)
                                .expect("cSC4ConstructionOccupant concrete (the original reads +0x200)")
                                .stage
                                .get())
                            .cast_unsigned();
                            query_debug_output(&format!(
                                "| Construction occupant state: {}\n",
                                detailed_construction_stage_name(stage)
                            ));
                        }
                    }
                }
            } else if st == 4 {
                let wealth = detailed_former_wealth_name(lot.get_occupant_wealth().0);
                let reason = detailed_vacate_reason_name(lot.get_vacate_reason().0);
                query_debug_output(&format!("| Former occupants were {wealth} wealth and vacated due to {reason}\n"));
            }
            let ts = ctx().traffic_sim();
            let ph = lot.as_property_holder();
            let j0 = ts.get_max_trip_capacity(ph.as_ref(), 0);
            let j1 = ts.get_max_trip_capacity(ph.as_ref(), 1);
            let j2 = ts.get_max_trip_capacity(ph.as_ref(), 2);
            let mut jobs = [0.0f32; 4];
            lot.get_jobs(&mut jobs);
            let (a, b, c) = (
                cfmt_f_07b(f64::from(jobs[1]), 1),
                cfmt_f_07b(f64::from(jobs[2]), 1),
                cfmt_f_07b(f64::from(jobs[3]), 1),
            );
            match lot.get_travel_designate() {
                Some(d) => {
                    let (mut dx, mut dz) = (0i32, 0i32);
                    d.get_location(&mut dx, &mut dz);
                    query_debug_output(&format!("| Jobs ${a} $${b} $$${c} -> ({dx}, {dz})\n"));
                }
                None => query_debug_output(&format!("| Jobs ${a} $${b} $$${c} - Travel Jobs ${j0} $${j1} $$${j2}\n")),
            }
        }

        let om = ctx().occupant_manager();
        let mut list: Vec<Rc<dyn OccupantInterface>> = Vec::new();
        om.get_occupants_by_standard_city_cells(&mut list, Some(&min), Some(&max), OCCUPANT_TYPE_BUILDING, 1);
        if let Some(first) = list.first() {
            if let Some(b) = first.as_building_occupant() {
                let mut s = b.get_exemplar_name().as_str().to_string();
                let p = b.get_building_profile();
                if p.word_8 != 0 {
                    let _ = write!(s, ", {}", p.word_8.cast_signed());
                }
                match p.wealth {
                    1 => s.push_str(" $"),
                    3 => s.push_str(" $$$"),
                    2 => s.push_str(" $$"),
                    _ => {}
                }
                query_debug_output(&format!("| Building: {s}\n"));
            }
            let mut s = EngineString::new();
            Self::describe_population(x, z, &mut s);
            if !s.as_str().is_empty() {
                query_debug_output(&format!("| Occupancy--building (tract): {}", s.as_str()));
            }
        }
        om.release_occupant_list(&mut list);

        let zone = ctx().zone_manager().get_zone_type(x, z).cast_unsigned();
        query_debug_output(&format!("| Zoned: {}\n", zone_name_07b(zone)));
        let alt = ctx().terrain().get_altitude(px, pz);
        query_debug_output(&format!("| Altitude: {}\n", cfmt_f_07b(f64::from(alt), 1)));
        let lv = ctx().land_value_sim();
        let intrinsic = lv
            .get_intrinsic_land_value_map()
            .expect("GetIntrinsicLandValueMap (the original does not test)")
            .get_cell_value(x, z);
        let total = lv.get_land_value(x, z);
        let lvt = detailed_land_value_type_name(lv.get_land_value_type(x, z));
        query_debug_output(&format!("| Land value, intrinsic: {intrinsic}, total: {total} ({lvt})\n"));
        let slope = match lot.as_ref() {
            None => lv.get_slope_map().expect("GetSlopeMap (the original does not test)").get_cell_value(x, z),
            Some(l) => l.get_slope(),
        };
        query_debug_output(&format!("| Slope: {}\n", cfmt_f_07b(f64::from(slope), 1)));
        // `unsigned char v81`: only the low byte of GetSupplyValue counts.
        let powered = ctx().power_sim().get_supply_value(x, z).trunc::<u8>();
        query_debug_output(&format!("| Powered: {}\n", if powered == 0 { "no" } else { "yes" }));
        let watered = ctx().plumbing_sim().is_cell_watered(x, z);
        query_debug_output(&format!("| Watered: {}\n", if watered { "yes" } else { "no" }));
        if zone == 14 {
            let (mut used, mut cap) = (0u32, 0u32);
            ctx().landfill_developer().get_landfill_usage(&mut used, &mut cap);
            // 64-bit cvtsi2ss of the u32 values and divss: without the *100 (original bug).
            let r = used.to_f32_lossy() / cap.to_f32_lossy();
            query_debug_output(&format!(
                "| Landfill use: {} / {} = {}%\n",
                used.cast_signed(),
                cap.cast_signed(),
                cfmt_f_07b(f64::from(r), 0)
            ));
        }

        let mut nets: Vec<Rc<dyn OccupantInterface>> = Vec::new();
        om.get_occupants_by_standard_city_cells(
            &mut nets,
            Some(&[x, z]),
            Some(&[x, z]),
            OCCUPANT_TYPE_NETWORK,
            0xffff_ffff,
        );
        for occ in &nets {
            query_debug_output("| Network: ");
            let Some(n) = occ.as_network_occupant() else { continue };
            for i in 0..=12u32 {
                if (DETAILED_NETWORK_MASK >> i) & 1 == 0 {
                    continue;
                }
                let ct = NeighborsSimulator_ConnectionType(DETAILED_CONNECTION_TYPE[i as usize]);
                let ty = NetworkManager_eNetworkType(i);
                if !n.is_of_type(ty) {
                    continue;
                }
                query_debug_output(&format!("{} ", DETAILED_NETWORK_NAMES[i as usize]));
                let dirs: [(&str, i32, i32); 4] =
                    [("W ", x - 1, z), ("N ", x, z - 1), ("E ", x + 1, z), ("S ", x, z + 1)];
                for (d, (label, cx, cz)) in dirs.iter().enumerate() {
                    if n.connects_to_neighbor(d.trunc::<i32>(), ty) {
                        query_debug_output(label);
                        write_connection_info(ct, *cx, *cz);
                    }
                }
            }
            query_debug_output("\n");
        }
        om.release_occupant_list(&mut nets);

        let ts = ctx().traffic_sim();
        let vol = ts
            .get_commercial_traffic_map()
            .expect("GetCommercialTrafficMap (the original does not test)")
            .get_cell_value(x, z);
        let cong = ts.get_congestion_map().expect("GetCongestionMap (the original does not test)").get_cell_value(x, z);
        query_debug_output(&format!("| Traffic Volume: {vol}   Traffic Congestion: {cong}\n"));
        let (x8, z8) = (x.trunc::<u16>(), z.trunc::<u16>());
        for t in 0..=9u32 {
            let d0 = ts.get_traffic_edge_density_at(x8, z8, TrafficSimulator_TravelType(t), false);
            query_debug_output(&format!("| Edge Density Matrix for travel type {t} (total = {}):\n", d0.total));
            if d0.total != 0 {
                let d1 = ts.get_traffic_edge_density_at(x8, z8, TrafficSimulator_TravelType(t), true);
                for r in 0..4 {
                    let (a, b) = (&d0.grid[r], &d1.grid[r]);
                    query_debug_output(&format!(
                        "| {:>3} {:>3} {:>3} {:>3}     {:>3} {:>3} {:>3} {:>3}\n",
                        a[0], a[1], a[2], a[3], b[0], b[1], b[2], b[3]
                    ));
                }
            }
        }
        query_debug_output("|-----------------------------------------------------------\n");

        // `ja` on the zone (unsigned); the TractDeveloper is only used in the R/C/I branches.
        let td_conc = td_rc.as_ref().map(concrete_tract_developer_21c);
        let td = || &**td_conc.as_ref().expect("GetTractDeveloper (the original does not test)");
        if zone <= 9 {
            if (14u32 >> zone) & 1 != 0 {
                write_zone_growth_info_21c(
                    td(),
                    x,
                    z,
                    &[("R$", 0x1010), ("R$$", 0x1020), ("R$$$", 0x1030)],
                    "R",
                    &["R$", "R$$", "R$$$"],
                );
            } else if (112u32 >> zone) & 1 != 0 {
                write_zone_growth_info_21c(
                    td(),
                    x,
                    z,
                    &[("Cs$", 0x3110), ("Cs$$", 0x3120), ("Cs$$$", 0x3130), ("Co$$", 0x3320), ("Co$$$", 0x3330)],
                    "C",
                    &["Cs$", "Cs$$", "Cs$$$", "Co$$", "Co$$$"],
                );
            } else if (896u32 >> zone) & 1 != 0 {
                write_zone_growth_info_21c(
                    td(),
                    x,
                    z,
                    &[
                        ("I resource", 0x4100),
                        ("I dirty", 0x4200),
                        ("I manufacturing", 0x4300),
                        ("I high tech", 0x4400),
                    ],
                    "I",
                    &["Ir", "Id", "Im", "Iht"],
                );
            }
        }
        stream.flush();
        GP_QUERY_OUTPUT_STREAM.with(|s| *s.borrow_mut() = None);
    }
}

#[cfg(test)]
mod write_detailed_debug_info_tests;

// =============================================================================================
//  Sheet R-O0-21d: the neighbor-connection and zone dialogs, the occupant's paths and OnMouseDownL.
//
// Unlike the original game, the two enum contexts are untyped pointers that point sometimes at the
// occupant (the query dialog), sometimes at a cell info (the zone-based and neighbor-connection
// dialogs), and the enum set function receives either family of enum function. In this port the
// cell context lives in its own statics ([`MP_ENUM_CELL_CONTEXT1`], [`MP_ENUM_CELL_CONTEXT2`],
// [`MP_ENUM_CELL_SET_FUNCTION`]), set and cleared at the same points.
// =============================================================================================

/// Cell info of 16 bytes: x at offset 0, z at 4, an id offset at 8 (512 in the zone dialog, `index << 9` in the neighbor dialog), and the `ConnectionType` at 12.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CellInfo {
    pub x: i32,
    pub z: i32,
    pub offset: i32,
    pub ty: u32,
}

/// Signature of the cell `EnumFuncs` (EnumFuncNeighborDialogSetValue/GetValue).
pub type CellEnumFn = fn(Option<&dyn WinInterface>, u32, &WinRef, &CellInfo) -> bool;

thread_local! {
    /// mpEnumSetFunction when the context is a tCellInfo.
    pub static ENUM_CELL_SET_FUNCTION: Cell<Option<CellEnumFn>> = const { Cell::new(None) };
    /// mpEnumContext1 when it is a tCellInfo.
    pub static ENUM_CELL_CONTEXT1: Cell<Option<CellInfo>> = const { Cell::new(None) };
    /// mpEnumContext2 when it is a tCellInfo.
    pub static ENUM_CELL_CONTEXT2: Cell<Option<CellInfo>> = const { Cell::new(None) };
}

/// Key identifying the airport statistics instance.
pub const AIRPORT_STATS_KEY: (u32, u32, u32) = (0x6534_284a, 0x67cd_5fa1, 0xca27_0e9d);
/// "Lost luggage" property of the airport statistics instance.
pub const PROP_AIRPORT_LOST_LUGGAGE: u32 = 0xaa60_e745;
/// Script instances used by the zone dialog: zone 12, zone 14, and the others.
pub const ZONE_DIALOG_12: u32 = 0x4a56_2da5;
pub const ZONE_DIALOG_14: u32 = 0xaa56_1f93;
pub const ZONE_DIALOG_OTHER: u32 = 0x6a56_1b3a;
/// Sound played when opening the zone 14 dialog.
pub const ZONE_DIALOG_14_SOUND: u32 = 0x2a62_c927;
/// Message sent when clicking without an automaton (type 718089459).
pub const MSG_QUERY_CLICK_NO_AUTOMATON: u32 = <msg::QueryClick as MessageId>::ID;
/// Occupant group 4099; its building path is marked "3".
pub const OCCUPANT_GROUP_PATHS_3: u32 = 4099;
/// Occupant type ID of buildings.
pub const OCCUPANT_TYPE_BUILDING_21D: u32 = 0x2781_28a0;
pub const OCCUPANT_TYPE_NETWORK_21D: u32 = 0xc772_bf98;

/// Sends the event data (1, id, 0, 0, 0), with `AddRef` and Release around it: no trait in av_iface.
fn sound_system_play_21d(ss: &dyn sl::SndSysInterface, kind: u32, id: u32) {
    ss.post_event_data(kind, id, 0, 0, 0);
}

/// Removes the path view from the scene and shuts it down (see [`remove_path_view`]).
fn remove_path_view_21d(pv: &Rc<QueryPathView>) {
    remove_path_view(pv);
}

impl ViewInputControlQuery {
    /// Sets or gets the lost-luggage property of the [`AIRPORT_STATS_KEY`] instance, looked up through the resource manager. Returns false on failure. The cell is not used, and the instance is not released.
    pub fn set_or_get_airport_lost_luggage(win: &dyn WinInterface, id: u32, set: bool, _x: i32, _z: i32) -> bool {
        let rm = ::av_res::exemplar_cache::sp_rm_slots().expect("SL::spRM null (the original breaks)");
        let key = PersistResourceKey {
            type_id: AIRPORT_STATS_KEY.0,
            group_id: AIRPORT_STATS_KEY.1,
            instance_id: AIRPORT_STATS_KEY.2,
        };
        let Some(res) = rm.get_resource(&key, IID_ISC_RES_EXEMPLAR) else { return false };
        let Some(ex) = res.role::<dyn ResExemplarInterface>() else { return false };
        let h = ex.as_isc_property_holder();
        Self::set_or_get_goofy_stat(win, id, set, h.as_ref(), PROP_AIRPORT_LOST_LUGGAGE)
    }

    /// Sets or gets the value of the control with the given `id`, switching on the ID. Airport and seaport IDs use the cell's (x, z). Neighbor IDs add the offset to the ID and pass the connection type. 4198 and 4199 use the quantity with scale 1.0, and 4202 uses the garbage scaling factor of the pollution simulator. 4136 (set only) sets the landfill developer's current budget in simoleons.
    /// Garbage IDs pass parameters the callee ignores (the cell for 4116, 4134 and 4135, the type for 4173); here the cell is passed. Always returns false.
    pub fn set_or_get_control_value(win: &dyn WinInterface, id: u32, set: bool, cell: &CellInfo) -> bool {
        let (x, z) = (cell.x, cell.z);
        let nid = |base: u32| (cell.offset.cast_unsigned()).wrapping_add(base);
        let ty = NeighborsSimulator_ConnectionType(cell.ty);
        match id {
            4113 => {
                Self::set_or_get_airport_air_traffic_volume(win, 4113, set, x, z);
            }
            4198 | 4199 => {
                Self::set_or_get_neighbor_connection_deal_commodity_amount(win, nid(id), set, x, z, ty, 1.0);
            }
            4135 => {
                Self::set_or_get_landfill_net_trash_this_month(win, 4135, set, x, z);
            }
            4171 => {
                Self::set_or_get_neighbor_connection_neighbor_city_name(win, nid(4171), set, x, z, ty);
            }
            4114 => {
                Self::set_or_get_airport_noise_pollution(win, 4114, set, x, z);
            }
            4115 => {
                Self::set_or_get_airport_maintenance_cost(win, 4115, set, x, z);
            }
            4116 => {
                Self::set_or_get_airport_lost_luggage(win, 4116, set, x, z);
            }
            4117 => {
                Self::set_or_get_seaport_sea_traffic_volume(win, 4117, set, x, z);
            }
            4134 => {
                Self::set_or_get_landfill_usage(win, 4134, set, x, z);
            }
            4136 => {
                if !set {
                    return false;
                }
                let city = ctx().city();
                let dev = city.get_landfill_developer().expect("GetLandfillDeveloper (the original does not test)");
                Self::set_static_control_simoleons(Some(win), 4136, dev.get_current_budget());
            }
            4200 => {
                Self::set_or_get_neighbor_connection_deal_value(win, nid(4200), set, x, z, ty);
            }
            4201 => {
                Self::set_or_get_neighbor_connection_deal_direction(win, nid(4201), set, x, z, ty);
            }
            4202 => {
                let scale = ctx().pollution_sim().get_garbage_scaling_factor();
                Self::set_or_get_neighbor_connection_deal_commodity_amount(win, nid(4202), set, x, z, ty, scale);
            }
            4216 => {
                Self::set_or_get_seaport_maintenance_cost(win, 4216, set, x, z);
            }
            4219 => {
                Self::set_or_get_airport_usage(win, 4219, set, x, z);
            }
            4220 => {
                Self::set_or_get_airport_capacity(win, 4220, set, x, z);
            }
            4221 => {
                Self::set_or_get_seaport_usage(win, 4221, set, x, z);
            }
            4222 => {
                Self::set_or_get_seaport_capacity(win, 4222, set, x, z);
            }
            4172 => {
                Self::set_or_get_neighbor_connection_neighbor_city_mayor_name(win, nid(4172), set, x, z, ty);
            }
            4173 => {
                Self::set_or_get_neighbor_connection_congestion(win, nid(4173), set, x, z, ty);
            }
            4174 => {
                Self::set_or_get_neighbor_connection_deal_exists(win, nid(4174), set, x, z, ty);
            }
            _ => {}
        }
        false
    }

    /// Runs `SetOrGetControlValue` in set mode for the control, then always recurses into its children (child ID 582615329). Returns true.
    pub fn enum_func_neighbor_dialog_set_value(
        parent: Option<&dyn WinInterface>,
        id: u32,
        child: &WinRef,
        cell: &CellInfo,
    ) -> bool {
        Self::set_or_get_control_value(parent.expect("cIGZWin* parent (the original does not test)"), id, true, cell);
        child.enum_children(IID_QUERY_ENUM, &mut |p, i, c| {
            Self::enum_func_neighbor_dialog_set_value(Some(p), i, c, cell)
        });
        true
    }

    /// Same as the set version, but reads the values instead.
    pub fn enum_func_neighbor_dialog_get_value(
        parent: Option<&dyn WinInterface>,
        id: u32,
        child: &WinRef,
        cell: &CellInfo,
    ) -> bool {
        Self::set_or_get_control_value(parent.expect("cIGZWin* parent (the original does not test)"), id, false, cell);
        child.enum_children(IID_QUERY_ENUM, &mut |p, i, c| {
            Self::enum_func_neighbor_dialog_get_value(Some(p), i, c, cell)
        });
        true
    }

    /// Opens the cell dialog `inst` and runs it modally with the neighbor enumerators applied to `cells`. Shared by the zone and neighbor-connection dialogs.
    /// The window has no parent and is centered. Its child with interface ID 1401345302 gets the query dialog window procedure. Filters and contexts are set, and the cells are assigned to each control. The location is saved before the modal and restored after it. If the result is 0 (OK) and `get_on_ok` is set, the values are read back, and the filter is cleared. The window is then destroyed and focus returns to the view. Returns whether the result was 0.
    fn run_cell_dialog_21d(inst: u32, cells: &[CellInfo], get_on_ok: bool) -> bool {
        if crate::view3_d_win::classic_panels_replaced() {
            return Self::open_cell_card(inst, cells);
        }
        let key = av_iface::iface::ResourceKey { type_id: 0, group_id: QUERY_DIALOG_GROUP, instance_id: inst };
        let Some(dlg) = create_window_from_script_no_parent(&key, 0x1000_0005) else { return false };
        dlg.pull_to_front();
        let proc_ = if dlg.query_interface(IID_QUERY_DIALOG_GEN) {
            let p = Rc::new(QueryDialogWinProc::new(dlg.clone()));
            p.add_ref();
            av_win::controls::set_win_proc(&dlg, Some(p.clone() as Rc<dyn av_win::win::WinProcInterface>));
            Some(p)
        } else {
            None
        };
        let filter: Rc<dyn av_win::win::WinMessageFilter> = Rc::new(QueryMessageFilter);
        dlg.enum_children(IID_QUERY_ENUM, &mut |_, _, c| Self::enum_func_set_filter(c, &filter));
        ENUM_CELL_SET_FUNCTION.with(|f| f.set(Some(Self::enum_func_neighbor_dialog_set_value)));
        WIN_QUERY_DIALOG.with(|w| *w.borrow_mut() = Some(dlg.clone()));
        if get_on_ok {
            ENUM_CELL_CONTEXT1.with(|c| c.set(cells.first().copied()));
            ENUM_CELL_CONTEXT2.with(|c| c.set(None));
        }
        for (i, cell) in cells.iter().enumerate() {
            dlg.enum_children(IID_QUERY_ENUM, &mut |p, id, c| {
                Self::enum_func_neighbor_dialog_set_value(Some(p), id, c, cell)
            });
            // DoNeighborConnectionQueryDialog: the first two cells go to mpEnumContext1/2
            // (the original `functionTable.a400[v57]` are the two globals right after the table).
            if !get_on_ok && i <= 1 {
                let slot = if i == 0 { &ENUM_CELL_CONTEXT1 } else { &ENUM_CELL_CONTEXT2 };
                slot.with(|c| c.set(Some(*cell)));
            }
        }
        let wm = av_win::services::wm().expect("RZ::WM (the original does not test)");
        let saver = ctx().win_location_saver();
        saver.restore_window_location(Some(&dlg), true);
        let r = wm.do_modal_win(&dlg);
        saver.save_window_location(Some(&dlg));
        ENUM_CELL_SET_FUNCTION.with(|f| f.set(None));
        ENUM_CELL_CONTEXT1.with(|c| c.set(None));
        ENUM_CELL_CONTEXT2.with(|c| c.set(None));
        WIN_QUERY_DIALOG.with(|w| w.borrow_mut().take());
        if get_on_ok && r == 0 {
            let cell = cells[0];
            dlg.enum_children(IID_QUERY_ENUM, &mut |p, id, c| {
                Self::enum_func_neighbor_dialog_get_value(Some(p), id, c, &cell)
            });
        }
        dlg.enum_children(IID_QUERY_ENUM, &mut |_, _, c| Self::enum_func_clear_filter(c, &filter));
        wm.destroy_window(&dlg);
        let view = ctx().view3d();
        let vw = view.as_igz_win().expect("AsIGZWin (the original does not test)");
        wm.set_focus(Some(&vw));
        drop(proc_);
        r == 0
    }

    /// Runs the zone-based query dialog for `zone` at (x, z). The script is [`ZONE_DIALOG_12`] for zone 12, [`ZONE_DIALOG_14`] for zone 14, and [`ZONE_DIALOG_OTHER`] for the rest. Zone 14 first uses the sound ID [`ZONE_DIALOG_14_SOUND`].
    /// The context cell is (x, z, 512) and the type field is set to 0. The children are set with the neighbor set-value enumerator and, on OK, read back with the get-value one.
    pub fn do_zone_based_query_dialog(zone: u32, x: u32, z: u32) -> bool {
        let inst = match zone {
            12 => ZONE_DIALOG_12,
            14 => {
                if let Some(ss) = ctx().try_ss() {
                    sound_system_play_21d(&*ss, 1, ZONE_DIALOG_14_SOUND);
                }
                ZONE_DIALOG_14
            }
            _ => ZONE_DIALOG_OTHER,
        };
        let cell = CellInfo { x: x.cast_signed(), z: z.cast_signed(), offset: 512, ty: 0 };
        Self::run_cell_dialog_21d(inst, &[cell], true)
    }

    /// Gets the building occupant's paths. The occupant's lot is looked up, and without one the function returns false. The lot is swapped for its travel designate when there is one, which is looked up twice. The traffic source is touched with its result ignored. The lot's rectangle is used, and the path field is set to 1, or to 3 if the occupant is of group 4099. Then all routes intersecting the lot's rectangle are shown. Returns true.
    pub fn get_building_occupant_paths(&self) -> bool {
        let occ = self.occupant.borrow().clone();
        let lm = ctx().lot_manager();
        let Some(mut lot) = lm.get_occupant_lot(occ.as_ref()) else { return false };
        if lot.get_travel_designate().is_some() {
            lot = lot.get_travel_designate().expect("GetTravelDesignate");
        }
        let _ = lot.as_traffic_source();
        let mut r = GridRect { x1: 0, y1: 0, x2: 0, y2: 0 };
        lot.get_bounding_rect(&mut r);
        self.put_query_rect([r.x1, r.y1, r.x2, r.y2]);
        self.put_route_mode(1);
        if occ_ref(occ.as_ref()).is_occupant_group(OCCUPANT_GROUP_PATHS_3) {
            self.put_route_mode(3);
        }
        self.show_all_routes_that_intersect_city_rect(&r);
        true
    }

    /// Gets the network occupant's paths. The city terrain is fetched and discarded. The rectangle starts as the occupant's cell. For the first type in 0..=12 that the occupant matches, each edge is checked, low byte first, using bit 2 of each edge-type byte. The first edge with that bit extends the rectangle to that neighbor (0: x-1, 1: z-1, 2: x+1, 3: z+1) and ends the search.
    /// In both cases the path field is set to 1 plus whether the occupant is of type 7, and all routes intersecting the rectangle are shown. Returns true.
    pub fn get_network_occupant_paths(&self) -> bool {
        let city = ctx().city();
        let _ = city.get_terrain();
        let occ = self.occupant();
        let Some(net) = qi_network(&*occ) else { return true };
        let mut pos = [0f32; 3];
        occ.get_position(&mut pos);
        let (mut cx, mut cz) = (0i32, 0i32);
        city.position_to_cell(pos[0], pos[2], &mut cx, &mut cz);
        self.put_query_rect([cx, cz, cx, cz]);
        'types: for t in 0..=12u32 {
            if !net.is_of_type(NetworkManager_eNetworkType(t)) {
                continue;
            }
            let mut flags = net.get_edge_types_flag(NetworkManager_eNetworkType(t)).cast_unsigned();
            for edge in 0..=3 {
                if flags & 4 != 0 {
                    self.put_query_rect(match edge {
                        0 => [cx.wrapping_sub(1), cz, cx, cz],
                        1 => [cx, cz.wrapping_sub(1), cx, cz],
                        2 => [cx, cz, cx.wrapping_add(1), cz],
                        _ => [cx, cz, cx, cz.wrapping_add(1)],
                    });
                    break 'types;
                }
                flags >>= 8;
            }
        }
        self.put_route_mode(i32::from(net.is_of_type(NetworkManager_eNetworkType(7))) + 1);
        let r = self.query_rect();
        self.show_all_routes_that_intersect_city_rect(&GridRect { x1: r[0], y1: r[1], x2: r[2], y2: r[3] });
        true
    }

    /// Removes and releases the path view held by the query. Without an occupant, returns false. For a building occupant (type [`OCCUPANT_TYPE_BUILDING_21D`]) it calls [`get_building_occupant_paths`]. For a network occupant (type 0xc772bf98) it calls [`get_network_occupant_paths`] and returns true. Any other type returns false.
    pub fn get_occupant_paths(&self) -> bool {
        let pv = self.path_view.borrow().clone();
        if let Some(pv) = pv {
            remove_path_view_21d(&pv);
            self.path_view.borrow_mut().take();
        }
        let Some(occ) = self.occupant.borrow().clone() else { return false };
        match occ.get_type() {
            OCCUPANT_TYPE_BUILDING_21D => self.get_building_occupant_paths(),
            OCCUPANT_TYPE_NETWORK_21D => {
                self.get_network_occupant_paths();
                true
            }
            _ => false,
        }
    }

    /// Handles a left mouse press at (x, y) with the given modifiers. For the timer, clears the cursor text (ID 0x2a456cb1) and hides the tip.
    /// Bit 0 of the modifiers: if there is an automaton at the point, it becomes the camera's followed object. Otherwise, if the message service is present, it sends a standard query message (type 0x2acd2cf3) with x and y as its data. A traffic light at the point changes state.
    /// Bit 1 toggles tract tracking at the picked cell divided by 4. The path field is set to 1. For type 1 it calls the occupant paths and returns true. Without an automaton the field is cleared, and when debug queries are enabled the pick is described into the three query strings. It then plays result sound 0 and returns true.
    /// If picking the terrain fails, the position is (0, 0, 0).
    pub fn on_mouse_down_l(&self, x: i32, y: i32, modifiers: u32) -> bool {
        self.timer.stop();
        self.view3d().clear_cursor_text(QUERY_CURSOR_TEXT);
        let tip = self.tip.borrow().clone().expect("+0x68 cISC4WinCalloutBox (the original does not test)");
        tip.as_igz_win().expect("cISC4WinCalloutBox::AsIGZWin (the original does not test)").hide_window();
        let mut auto: Option<Rc<dyn AutomatonInterface>> = None;
        if modifiers & 1 != 0 {
            auto = Self::pick_automaton(x, y);
            if auto.is_some() {
                let city = ctx().city();
                city.get_vehicle_manager()
                    .expect("GetVehicleManager (the original does not test)")
                    .set_camera_follow(auto.as_ref());
            } else if let Some(ms2) = sl_ms2() {
                let m = framework::message2::StandardMessage::new();
                framework::message2::Message2::set_type(&*m, MSG_QUERY_CLICK_NO_AUTOMATON);
                framework::message2::Message2::set_data(&*m, 1, u64::from(x.cast_unsigned()));
                framework::message2::Message2::set_data(&*m, 2, u64::from(y.cast_unsigned()));
                let m: framework::message2::MessageRef = m;
                ms2.message_send(&m);
            }
            if let Some(prop) = Self::pick_stoplight_prop(x, y) {
                let city = ctx().city();
                city.get_traffic_network()
                    .expect("GetTrafficNetwork (the original does not test)")
                    .switch_stoplight_states(Some(&prop));
            }
        }
        if modifiers & 2 != 0 {
            let mut pos = [0f32; 3];
            self.view3d().pick_terrain(x, y, &mut pos, false);
            let (mut cx, mut cz) = (0i32, 0i32);
            ctx().city().position_to_cell(pos[0], pos[2], &mut cx, &mut cz);
            ctx().residential_sim().toggle_tract_tracking(cx / 4, cz / 4);
        }
        self.mouse_down.set(1);
        if self.query_type() == 1 {
            self.get_occupant_paths();
            return true;
        }
        if auto.is_none() {
            self.mouse_down.set(0);
            let debug = is_debug_query_enabled();
            GS_QUERY_STRINGS.with(|g| {
                let mut g = g.borrow_mut();
                let [a, b, c] = &mut *g;
                Self::describe_pick(x, y, a, b, c, debug);
            });
        }
        self.base.play_result_sound(0);
        true
    }

    /// Describes what is under (x, y) into the three strings, starting from "Query", "Query extra: none" and "Query extra2: none". Without a 3D view only those are kept.
    /// The picked occupant becomes the building of its lot. Without an occupant, the building of the lot under the terrain pick is used. With an occupant, it plays the query sound and opens the neighbor-connection dialog for networks (0xa821ef94) or poles (0xa8c86142), and the query dialog (property 709468037) or the zone dialog for zones 11, 12 and 14. Otherwise it plays sound 0xaa62c9d5.
    /// For networks, the underground part (0x4a10afc2) or the piece and traffic go into the first string. For the cell, it opens the zone dialog if none was opened and writes the detailed debug info when `debug` is set. It then adds the lot name ("%s_%08x" of its configuration), the building (the occupant's, or the first building-type occupant in the lot's rectangle), population, demand, EQ/HQ, and the cell description.
    pub fn describe_pick(
        x: i32,
        y: i32,
        s1: &mut EngineString,
        s2: &mut EngineString,
        s3: &mut EngineString,
        debug: bool,
    ) {
        set_text(s1, "Query");
        set_text(s2, "Query extra: none");
        set_text(s3, "Query extra2: none");
        let Some(view) = ctx().try_view3d() else { return };
        let mut bld_name = EngineString::from_str("empty");
        let filter: Rc<dyn OccupantFilterInterface> = QueriableOccupantFilter::default().into_rc();
        let city = || ctx().city();
        let lm = || ctx().lot_manager();
        let zm = || ctx().zone_manager();
        // The position comes from PickTerrain or from the occupant.
        let mut pos = [0f32; 3];
        let mut occ = pick_queriable_occupant(x, y, Some(&filter));
        if occ.is_none() {
            if view.pick_terrain(x, y, &mut pos, false) {
                let (mut cx, mut cz) = (0i32, 0i32);
                city().position_to_cell(pos[0], pos[2], &mut cx, &mut cz);
                if let Some(lot) = lm().get_lot(cx, cz, false)
                    && let Some(b) = lot.get_building()
                {
                    occ = Some(b.as_occupant());
                }
            }
        } else if let Some(lot) = lm().get_occupant_lot(occ.as_ref())
            && let Some(b) = lot.get_building()
        {
            occ = Some(b.as_occupant());
        }
        // Next step: PickTerrain again (L1002cd14e), the cell of the position (L1002cd64c) or the end.
        enum Next {
            Terrain,
            Cell,
            Done,
        }
        let mut zone_dialog_done = false; // v35
        let mut keep: Option<Rc<dyn OccupantInterface>> = None; // v28, after the occupant branch
        let next = match occ.take() {
            None => Next::Terrain,
            Some(o) => {
                let ty = o.get_type();
                play_occupant_query_sound(Some(&o));
                let net = qi_network(&*o);
                let check_prop = if net.is_some() {
                    Self::do_neighbor_connection_query_dialog(&*o);
                    true
                } else if o.as_power_pole_occupant().is_some() {
                    Self::do_neighbor_connection_query_dialog(&*o);
                    false
                } else {
                    true
                };
                let mut zone_dialog = false; // v89
                if check_prop {
                    let h = o.as_property_holder();
                    if prop_u32_07b_opt(h.as_ref(), PROP_QUERY_DIALOG_INSTANCE).is_some() {
                        Self::do_query_dialog(&o);
                        zone_dialog_done = true;
                    } else {
                        let mut p = [0f32; 3];
                        o.get_position(&mut p);
                        let (mut cx, mut cz) = (0i32, 0i32);
                        city().position_to_cell(p[0], p[2], &mut cx, &mut cz);
                        let zone = zm().get_zone_type(cx, cz).cast_unsigned();
                        if zone_has_query_dialog_21d(zone) {
                            Self::do_zone_based_query_dialog(zone, cx.cast_unsigned(), cz.cast_unsigned());
                            zone_dialog = true;
                            zone_dialog_done = true;
                        } else {
                            if let Some(ss) = ctx().try_ss() {
                                sound_system_play_21d(&*ss, 1, QUERY_NO_DIALOG_SOUND_21D);
                            }
                            zone_dialog_done = false;
                        }
                    }
                } else {
                    zone_dialog_done = true;
                }
                let described = if ty == OCCUPANT_TYPE_BUILDING_21D {
                    if !zone_dialog {
                        o.get_position(&mut pos);
                        keep = Some(o.clone());
                    }
                    true
                } else if ty == OCCUPANT_TYPE_NETWORK_21D {
                    if let Some(ug) = UndergroundQuery21d::of(&o) {
                        Self::describe_underground_21d(&ug, &mut pos, s1);
                    } else if let Some(n) = qi_network(&*o) {
                        Self::describe_network_piece_21d(&*o, &*n, &mut pos, s1, debug);
                    }
                    true
                } else {
                    false
                };
                drop(net);
                drop(o);
                if zone_dialog {
                    Next::Done
                } else if !described {
                    Next::Terrain
                } else {
                    Next::Cell
                }
            }
        };
        let (mut cx, mut cz) = (0i32, 0i32);
        let at_cell = match next {
            Next::Done => false,
            Next::Cell => {
                city().position_to_cell(pos[0], pos[2], &mut cx, &mut cz);
                true
            }
            Next::Terrain => {
                if view.pick_terrain(x, y, &mut pos, false) {
                    city().position_to_cell(pos[0], pos[2], &mut cx, &mut cz);
                    true
                } else {
                    false
                }
            }
        };
        if !at_cell {
            return;
        }
        // L1002cd64c
        if !zone_dialog_done {
            let zone = zm().get_zone_type(cx, cz).cast_unsigned();
            if zone_has_query_dialog_21d(zone) {
                Self::do_zone_based_query_dialog(zone, cx.cast_unsigned(), cz.cast_unsigned());
            }
        }
        if debug {
            Self::write_detailed_debug_info(cx, cz);
        }
        let mut p1 = [cx, cz];
        let mut p2 = [cx, cz];
        let mut lot_name = EngineString::from_str("no lot template");
        let lot = lm().get_lot(cx, cz, false);
        if let Some(lot) = &lot {
            let mut r = GridRect::<i32>::default();
            lot.get_bounding_rect(&mut r);
            p1 = [r.x1, r.y1];
            p2 = [r.x2, r.y2];
            lot.get_location(&mut cx, &mut cz);
            if let Some(cfg) = lot.get_lot_configuration() {
                let mut name = EngineString::new();
                cfg.get_name(&mut name);
                let id = cfg.get_id();
                set_text(&mut lot_name, &format!("{}_{:08x}", name.as_str(), id.cast_unsigned()));
            }
        }
        let zone = zm().get_zone_type(cx, cz).cast_unsigned();
        if keep.is_none() {
            let om = ctx().occupant_manager();
            let mut list: Vec<Rc<dyn OccupantInterface>> = Vec::new();
            om.get_occupants_by_standard_city_cells(&mut list, Some(&p1), Some(&p2), OCCUPANT_TYPE_BUILDING_21D, 1);
            if let Some(first) = list.first() {
                keep = Some(first.clone());
            }
            om.release_occupant_list(&mut list);
        }
        match &keep {
            None => {
                if lot.is_none() {
                    bld_name.append(": no lot");
                }
                describe_demand(cx, cz, s2);
            }
            Some(b) => {
                describe_building(b, &mut bld_name);
                let mut a = EngineString::new();
                Self::describe_population(cx, cz, &mut a);
                let mut d = EngineString::new();
                describe_demand(cx, cz, &mut d);
                set_text(s2, &format!("{} {}\n", a.as_str(), d.as_str()));
            }
        }
        let rs = ctx().residential_sim();
        let eq = rs.get_cell_eq(cx.cast_unsigned(), cz.cast_unsigned());
        let hq = rs.get_cell_hq(cx.cast_unsigned(), cz.cast_unsigned());
        s2.append(&format!(" EQ: {} HQ: {}", c_fmt_f_21d(f64::from(eq), 6), c_fmt_f_21d(f64::from(hq), 6)));
        let mut cell = EngineString::new();
        describe_cell(zone, &pos, &mut cell);
        if s1.strlen() >= 11 {
            let t = format!("[Building {}] [Lot: {}] {}\n", bld_name.as_str(), lot_name.as_str(), s1.as_str());
            set_text(s3, &t);
        } else {
            set_text(s3, &format!("[Building {}] [Lot: {}]\n", bld_name.as_str(), lot_name.as_str()));
        }
        set_text(s1, &format!("Query cell ({cx}, {cz}): {}\n", cell.as_str()));
    }

    /// Part of the pick description for underground occupants: reads the query data, the position into `pos`, the flip and the rotation, then formats the first string with the cell.
    fn describe_underground_21d(ug: &dyn UndergroundOccupantQuery21d, pos: &mut [f32; 3], s1: &mut EngineString) {
        let (mut id, mut unused) = (0u32, 0i32);
        let mut floors = [0f32; 4];
        let mut height = 0f32;
        ug.get_query_data(&mut id, &mut unused, &mut floors, &mut height);
        ug.get_position(pos);
        let flip = ug.get_flip();
        let rot = ug.get_rotation();
        let (mut cx, mut cz) = (0i32, 0i32);
        ctx().city().position_to_cell(pos[0], pos[2], &mut cx, &mut cz);
        let f = |v: f32| c_fmt_f_21d(f64::from(v), 6);
        set_text(
            s1,
            &format!(
                "Query cell ({cx}, {cz}): Id {id:08x}, flip: {}, rotation: {rot}, model Y Height {}, floor heights {} {} {} {}\n",
                if flip { "yes" } else { "no" },
                f(height),
                f(floors[0]),
                f(floors[1]),
                f(floors[2]),
                f(floors[3]),
            ),
        );
    }

    /// The network-piece part of the pick description: piece ID, rotation and flip, the occupant's position
    /// and cell, and the first formatted string. The capacity (1 for a network, or 2 if it is 0) and the
    /// volume (the air-polluting traffic map value, times 10) are appended, with the congestion as f32.
    /// The detailed debug info is written with `debug`.
    fn describe_network_piece_21d(
        o: &dyn OccupantInterface,
        n: &dyn NetworkOccupantInterface,
        pos: &mut [f32; 3],
        s1: &mut EngineString,
        debug: bool,
    ) {
        let piece = n.piece_id();
        let rot = n.get_rotation();
        let flip = n.get_flip();
        o.get_position(pos);
        let (mut cx, mut cz) = (0i32, 0i32);
        ctx().city().position_to_cell(pos[0], pos[2], &mut cx, &mut cz);
        set_text(
            s1,
            &format!(
                "Query cell ({cx}, {cz}): Piece Id: {:08x}, Rotation:{rot}, Flipped:{} \n",
                piece.cast_unsigned(),
                i32::from(flip)
            ),
        );
        let ts = ctx().traffic_sim();
        let mut cap = ts.get_capacity(TrafficSimulator_NetworkType(1), cx, cz);
        if cap == 0.0 {
            cap = ts.get_capacity(TrafficSimulator_NetworkType(2), cx, cz);
        }
        let map = ts.get_air_polluting_traffic_map().expect("GetAirPollutingTrafficMap (the original does not test)");
        let vol = i32::from(map.get_cell_value(cx, cz)) * 10;
        let cong = vol.to_f32_lossy() / cap;
        s1.append(&format!(
            ", traffic cap({}) vol({vol}) cong({})",
            c_fmt_f_21d(f64::from(cap), 0),
            c_fmt_f_21d(f64::from(cong), 6)
        ));
        if debug {
            Self::write_detailed_debug_info(cx, cz);
        }
    }

    /// Only applies when the occupant's cell lies on the edge (x 0 or CellCountX-1, or z 0 or CellCountZ-1).
    /// The connection type comes from [`neighbor_connection_type_21d`] (4 without a network). The valid
    /// neighbor cells from the X and Z offset tables, checked for a connection, go into the list, with `index << 9`.
    /// With 1 or 2 cells, the dialog of [`neighbor_dialog_instance_21d`] runs (without the get on OK).
    /// Returns `modal result == 0`.
    pub fn do_neighbor_connection_query_dialog(occ: &dyn OccupantInterface) -> bool {
        let mut pos = [0f32; 3];
        occ.get_position(&mut pos);
        let city = ctx().city();
        let (mut cx, mut cz) = (0i32, 0i32);
        city.position_to_cell(pos[0], pos[2], &mut cx, &mut cz);
        if cx != 0 && cx != city.cell_count_x() - 1 && cz != 0 && cz != city.cell_count_z() - 1 {
            return false;
        }
        let net = qi_network(occ);
        let ty = match &net {
            None => 4,
            Some(n) => neighbor_connection_type_21d(|t| n.is_of_type(NetworkManager_eNetworkType(t))),
        };
        let mut cells: Vec<CellInfo> = Vec::new();
        for i in 0..4 {
            let x = cx + NEIGHBOR_X_OFFSETS[i];
            let z = cz + NEIGHBOR_Z_OFFSETS[i];
            if ::av_sim::neighbors_simulator::NeighborsSimulator::is_valid_connection_cell(x, z, None) {
                let ns = ctx().neighbors_sim();
                if ns.find_connection(NeighborsSimulator_ConnectionType(ty), x, z).is_some() {
                    cells.push(CellInfo { x, z, offset: (cells.len().trunc::<i32>()) << 9, ty });
                }
            }
        }
        let r = if cells.len() == 1 || cells.len() == 2 {
            let inst =
                neighbor_dialog_instance_21d(ty, cells.len()).expect("type 9: v44 not initialized in the original");
            Self::run_cell_dialog_21d(inst, &cells, false)
        } else {
            false
        };
        drop(net);
        r
    }
}

/// IID of the underground occupant interface, queried when describing a pick.
pub const IID_UNDERGROUND_OCCUPANT_21D: u32 = 0x4a10_afc2;
/// Sound when the occupant opens no dialog at all.
pub const QUERY_NO_DIALOG_SOUND_21D: u32 = 0xaa62_c9d5;
/// Neighbor-cell offsets for the X and Z axes, used by the neighbor connection dialog. Verified by test `neighbor_offsets_from_binary`.
pub const NEIGHBOR_X_OFFSETS: [i32; 4] = [-1, 0, 1, 0];
pub const NEIGHBOR_Z_OFFSETS: [i32; 4] = [0, -1, 0, 1];

/// UndergroundOccupant by IID 0x4a10afc2 (network subobject): the slots `DescribePick` uses.
/// Answered by [`UndergroundQuery21d`] over the object's faces.
pub trait UndergroundOccupantQuery21d {
    fn get_query_data(&self, id: &mut u32, a: &mut i32, floors: &mut [f32; 4], height: &mut f32);
    fn get_position(&self, pos: &mut [f32; 3]);
    fn get_flip(&self) -> bool;
    fn get_rotation(&self) -> i32;
}

/// The UndergroundOccupant* the interface lookup (0x4a10afc2) gives (DescribePick): av_networks answers
/// that IID with its UndergroundOccupant face (`GetQueryData`); the Occupant and
/// NetworkOccupant slots the same object has come from its other faces.
struct UndergroundQuery21d {
    occ: Rc<dyn OccupantInterface>,
    ug: Rc<dyn av_iface::UndergroundOccupant>,
    net: Rc<dyn NetworkOccupantInterface>,
}

impl UndergroundQuery21d {
    fn of(o: &Rc<dyn OccupantInterface>) -> Option<Self> {
        let ug = o.as_underground_occupant()?;
        let net = o.as_network_occupant().expect("cSC4UndergroundOccupant is a cSC4NetworkOccupant");
        Some(Self { occ: o.clone(), ug, net })
    }
}

impl UndergroundOccupantQuery21d for UndergroundQuery21d {
    fn get_query_data(&self, id: &mut u32, a: &mut i32, floors: &mut [f32; 4], height: &mut f32) {
        self.ug.get_query_data(id, a, floors, height);
    }
    fn get_position(&self, pos: &mut [f32; 3]) {
        self.occ.get_position(pos);
    }
    fn get_flip(&self) -> bool {
        self.net.get_flip()
    }
    fn get_rotation(&self) -> i32 {
        self.net.get_rotation()
    }
}

/// Zones that have a query dialog: `zone <= 14 && (0x5800 >> zone) & 1`, i.e. 11, 12 and 14.
pub fn zone_has_query_dialog_21d(zone: u32) -> bool {
    zone <= 14 && (0x5800u64 >> zone) & 1 != 0
}

/// Tests `is_of_type` on 11 (result discarded), 0, 6, 12, 2, 7, 8, 9, 1, 4, in that order. The last true result wins (0→2, 6→8, 12→12, 2→3, 7→6, 8→7, 9→11, 1→1, 4→5), and 10 if none matches.
pub fn neighbor_connection_type_21d(mut is_of_type: impl FnMut(u32) -> bool) -> u32 {
    let _ = is_of_type(11);
    let map: [(u32, u32); 9] = [(0, 2), (6, 8), (12, 12), (2, 3), (7, 6), (8, 7), (9, 11), (1, 1), (4, 5)];
    let hits: Vec<bool> = map.iter().map(|&(t, _)| is_of_type(t)).collect();
    let mut ty = if hits[0] { 2 } else { 10 };
    for (i, &(_, v)) in map.iter().enumerate().skip(1) {
        if hits[i] {
            ty = v;
        }
    }
    ty
}

/// The neighbor-connection dialog's script instance is chosen by type and cell count (1 or 2). Type 9, and types outside 1..12, leave the instance uninitialized; here this yields `None`.
pub fn neighbor_dialog_instance_21d(ty: u32, count: usize) -> Option<u32> {
    let (one, two) = match ty {
        2 | 3 | 8 | 10 | 12 => (0xca56_6f94, 0xaa5e_14cc),
        1 | 6 | 7 | 11 => (0xea56_6a49, 0x4a5e_7ed3),
        4 => (0x4a56_6c14, 0x8a5e_7bd2),
        5 => (0x4a56_6d6e, 0x2a5e_7490),
        _ => return None,
    };
    Some(if count == 1 { one } else { two })
}

/// `%.Nf` of the original's printf (NaN and infinities like libc).
fn c_fmt_f_21d(v: f64, prec: usize) -> String {
    if v.is_nan() {
        if v.is_sign_negative() { "-nan".into() } else { "nan".into() }
    } else if v.is_infinite() {
        if v < 0.0 { "-inf".into() } else { "inf".into() }
    } else {
        format!("{v:.prec$}")
    }
}

// The non-virtual calls go through [`QueryMessageHooks`] (in the game, [`QueryMessageCalls`]); the test substitutes its own implementations.

/// Message that recalculates coverage: fetches the coverage helper, then recalculates.
pub const MSG_QUERY_RECALC_COVERAGE: u32 = <msg::Msg0a456d96 as MessageId>::ID;
/// Message that zeroes the tip-off field.
pub const MSG_QUERY_TIP_OFF: u32 = <msg::CityPreShutdown as MessageId>::ID;
/// Message that re-sends a mouse move at the cursor's current screen position, with no flags.
pub const MSG_QUERY_MOUSE_REFRESH: u32 = <msg::ViewChanged as MessageId>::ID;
/// Message that updates paths.
pub const MSG_QUERY_UPDATE_PATHS: u32 = <msg::ViewDirty as MessageId>::ID;
/// Every 10 days, runs the enum-set function over the query dialog's children.
pub const MSG_QUERY_DIALOG_TICK: u32 = <msg::Daily as MessageId>::ID;
/// Occupant types handled by the tip's switch.
pub const OCC_TYPE_BUILDING_21B: u32 = 0x2781_28a0;
pub const OCC_TYPE_NETWORK_21B: u32 = 0xc772_bf98;
pub const OCC_TYPE_PROP_21B: u32 = 0xa823_821e;
pub const OCC_TYPE_FLORA_21B: u32 = 0x7475_8926;
/// Occupant types whose tip is only a LTEXT title (resource group 0xea5524eb).
pub const OCC_TYPE_TITLE_A_21B: u32 = 0x2890_d4de;
pub const OCC_TYPE_TITLE_B_21B: u32 = 0x6a11_bd2b;
/// Key (type, group) of the tip's icons is 0x46a006b0856ddbac; this constant is its low 32 bits.
pub const QUERY_TIP_ICON_TYPE: u32 = 0x856d_dbac;
pub const QUERY_TIP_ICON_GROUP: u32 = 0x46a0_06b0;

/// `%.1f` of the original's printf: NaN and infinities like libc (without Rust's "NaN").
fn c_fmt_1f_21b(v: f64) -> String {
    if v.is_nan() {
        if v.is_sign_negative() { "-nan".into() } else { "nan".into() }
    } else if v.is_infinite() {
        if v < 0.0 { "-inf".into() } else { "inf".into() }
    } else {
        format!("{v:.1}")
    }
}

/// The non-virtual calls (and the window manager access) made by `do_message`. The default bodies are this crate's own functions.
pub trait QueryMessageHooks {
    /// Recalculates coverage on the helper.
    fn recalc_coverage(&self, h: &Rc<CoverageRadiusEffectHelper>) {
        h.recalc_coverage();
    }
    /// Returns the cursor's screen position.
    fn cursor_screen_position(&self) -> (i32, i32) {
        av_win::services::wm().expect("RZ::WM()").get_cursor_screen_position()
    }
    /// Forwards a mouse move at x, y with no flags to the query's own handler.
    fn on_mouse_move(&self, q: &Rc<ViewInputControlQuery>, x: i32, y: i32, flags: u32) {
        q.on_mouse_move(x, y, flags);
    }
    /// Updates the query's paths.
    fn update_paths(&self, q: &ViewInputControlQuery) {
        q.update_paths();
    }
    /// Enumerates the children of the query dialog with ID `IID_QUERY_ENUM` (0x22ba0121), using the
    /// enum set function and context 1.
    fn enum_dialog_ctx1(&self, dlg: &av_win::win::WinRef, f: QueryEnumFn, ctx: &Rc<dyn OccupantInterface>) {
        dlg.enum_children(IID_QUERY_ENUM, &mut |p, id, c| f(Some(p), id, c, Some(ctx)));
    }
    /// Same as the enum-set call above, using the second enum context.
    fn enum_dialog_ctx2(&self, dlg: &av_win::win::WinRef, f: QueryEnumFn, ctx: &Rc<dyn OccupantInterface>) {
        dlg.enum_children(IID_QUERY_ENUM, &mut |p, id, c| f(Some(p), id, c, Some(ctx)));
    }
    /// Fills the title and text with the terrain summary.
    fn terrain_summary_info(&self, q: &ViewInputControlQuery, t: &mut EngineString, x: &mut EngineString) {
        q.get_terrain_summary_info(t, x);
    }
    /// Fills the title and text with a building occupant's traffic info, plus a `u32` output.
    fn building_occupant_traffic_info(
        &self,
        q: &ViewInputControlQuery,
        t: &mut EngineString,
        x: &mut EngineString,
        icon: &mut u32,
    ) {
        q.get_building_occupant_traffic_info(t, x, icon);
    }
    /// Fills the title and text with a network occupant's traffic info.
    fn network_occupant_traffic_info(&self, q: &ViewInputControlQuery, t: &mut EngineString, x: &mut EngineString) {
        q.get_network_occupant_traffic_info(t, x);
    }
    /// Fills the title and text for a building occupant's tip, plus two `u32` outputs and an `f32` output.
    fn building_occupant_tip_info(
        &self,
        q: &ViewInputControlQuery,
        t: &mut EngineString,
        x: &mut EngineString,
        icon: &mut u32,
        meter: &mut u32,
        level: &mut f32,
    ) {
        q.get_building_occupant_tip_info(t, x, icon, meter, level);
    }
    /// Fills only the title for a prop occupant; the text argument is not used.
    fn prop_occupant_summary_info(&self, q: &ViewInputControlQuery, t: &mut EngineString) {
        q.get_prop_occupant_summary_info(t, &mut EngineString::from_str(""));
    }
    /// Like the prop summary above, fills only the title for flora occupants.
    fn flora_occupant_summary_info(&self, q: &ViewInputControlQuery, t: &mut EngineString) {
        q.get_flora_occupant_summary_info(t, &mut EngineString::from_str(""));
    }
    /// Fills the title and text with a network occupant's summary.
    fn network_occupant_summary_info(&self, q: &ViewInputControlQuery, t: &mut EngineString, x: &mut EngineString) {
        q.get_network_occupant_summary_info(t, x);
    }
    /// Looks up a localized string by group and instance.
    fn sl_string(&self, group: u32, instance: u32) -> String {
        crate::app_statics::sl_string_load(group, instance, true).unwrap_or_default()
    }
    /// Looks up the buffer for a key, using color type 1.
    fn sl_buffer(&self, key: &PersistResourceKey) -> Option<Rc<dyn BufferInterface>> {
        ::av_lib::sl_buffer::SLBuffer::from_key(key, 1, false).buffer.clone()
    }
    /// Sets the tip's title and text on the query.
    fn set_tip(&self, q: &ViewInputControlQuery, t: &EngineString, x: &EngineString) {
        q.set_tip(Some(t), Some(x));
    }
}

/// mpEnumSetFunction.
pub type QueryEnumFn =
    fn(Option<&dyn WinInterface>, u32, &av_win::win::WinRef, Option<&Rc<dyn OccupantInterface>>) -> bool;

/// The real calls of `DoMessage`.
pub struct QueryMessageCalls;
impl QueryMessageHooks for QueryMessageCalls {}

impl ViewInputControlQuery {
    /// Handles a message by its type: 0x0a456d96 recalculates the coverage (via the view's coverage helper);
    /// 0x26d31ec2 zeroes the tip-off field; 0xa6b79602 repeats the mouse move at the cursor position (flags 0);
    /// 0x69247dc7 updates paths; 0x0a456d95 builds the tip.
    /// 0x66956814 runs when the simulator's day number is a multiple of 10: it runs the dialog's enum-set function and context, then enumerates children with ID 0x22ba0121, using context 1 and then 2.
    /// Always returns false.
    pub fn do_message(self: &Rc<Self>, msg: &framework::message2::MessageRef) -> bool {
        self.do_message_with(msg.get_type(), &QueryMessageCalls)
    }

    /// Body of `do_message`, routing its non-virtual calls through `h`.
    pub fn do_message_with(self: &Rc<Self>, ty: u32, h: &dyn QueryMessageHooks) -> bool {
        match ty {
            MSG_QUERY_RECALC_COVERAGE => {
                let helper =
                    self.view3d().get_coverage_helper().expect("GetCoverageHelper (the original does not test)");
                h.recalc_coverage(&helper);
            }
            MSG_QUERY_TIP_OFF => self.put_tip_enabled(0),
            MSG_QUERY_MOUSE_REFRESH => {
                let (x, y) = h.cursor_screen_position();
                h.on_mouse_move(self, x, y, 0);
            }
            MSG_QUERY_UPDATE_PATHS => h.update_paths(self),
            MSG_QUERY_MOUSE_TIP => self.do_query_tip(h),
            MSG_QUERY_DIALOG_TICK => {
                let sim = ctx().simulator();
                let day = sim.get_sim_date().expect("GetSimDate (the original does not test)").day_number();
                if day % 10 != 0 {
                    return false;
                }
                // The occupant dialogs refresh here (the cell dialogs never do), and so do their cards.
                QUERY_CARD.with_borrow_mut(|c| {
                    if let Some(c) = c
                        && matches!(c.card.subject, QueryCardSubject::Occupant(_))
                    {
                        c.card.revision = c.card.revision.wrapping_add(1);
                    }
                });
                let Some(dlg) = WIN_QUERY_DIALOG.with(|w| w.borrow().clone()) else { return false };
                let Some(f) = ENUM_SET_FUNCTION.with(|f| f.get()) else { return false };
                if let Some(c1) = ENUM_CONTEXT1.with(|c| c.borrow().clone()) {
                    h.enum_dialog_ctx1(&dlg, f, &c1);
                }
                if let Some(c2) = ENUM_CONTEXT2.with(|c| c.borrow().clone()) {
                    h.enum_dialog_ctx2(&dlg, f, &c2);
                }
            }
            _ => {}
        }
        false
    }

    /// Builds the tip for the 0x0a456d95 message. With the tip-off field set, the title and text start empty,
    /// icon 0, meter 0, level 0.5.
    /// With no occupant: if the terrain summary flag is set, the terrain summary is used; otherwise, if the
    /// position flag is unset, nothing is done.
    /// Traffic type 1: a network gives the network traffic info, a building gives the building traffic info
    /// (with the icon). Otherwise, by type: a building gives the building tip info; prop and flora give the
    /// summary in the title; a network gives the network summary; two types get only a LTEXT title.
    /// With the position flag: an empty title becomes "Terrain", and the text gets a separator (if it already
    /// has content) followed by the position (x, y, z to one decimal) from the position fields and the cell
    /// coordinates (x and z times 0.0625, truncated to integers).
    /// With a `tip` and icon: set the background image (icon, 12, 10), set the icon meter (meter, 5, level) or
    /// (0, 0, 0.0) without a meter, set the tip, and clear the cursor text with 0x2a456cb1 on the view.
    /// Otherwise the tip is hidden, and the view (if any) gets the cursor text set with 0x2a456cb1, 0, title, text, 0.
    pub fn do_query_tip(&self, h: &dyn QueryMessageHooks) {
        if self.tip_enabled() == 0 {
            return;
        }
        let mut title = EngineString::from_str("");
        let mut text = EngineString::from_str("");
        let (mut icon, mut meter, mut level) = (0u32, 0u32, 0.5f32);
        let occ = self.occupant.borrow().clone();
        match occ {
            None => {
                if self.hover_found() != 0 {
                    h.terrain_summary_info(self, &mut title, &mut text);
                } else if self.terrain_query_enabled.get() == 0 {
                    return;
                }
            }
            Some(o) if self.query_type() == 1 => match o.get_type() {
                OCC_TYPE_NETWORK_21B => h.network_occupant_traffic_info(self, &mut title, &mut text),
                OCC_TYPE_BUILDING_21B => h.building_occupant_traffic_info(self, &mut title, &mut text, &mut icon),
                _ => {}
            },
            Some(o) => match o.get_type() {
                OCC_TYPE_BUILDING_21B => {
                    h.building_occupant_tip_info(self, &mut title, &mut text, &mut icon, &mut meter, &mut level);
                }
                OCC_TYPE_PROP_21B => h.prop_occupant_summary_info(self, &mut title),
                OCC_TYPE_NETWORK_21B => h.network_occupant_summary_info(self, &mut title, &mut text),
                OCC_TYPE_TITLE_A_21B => set_text(&mut title, &h.sl_string(QUERY_TEXT_GROUP, 0x0a5b_b9fd)),
                OCC_TYPE_TITLE_B_21B => set_text(&mut title, &h.sl_string(QUERY_TEXT_GROUP, 0x4a5b_ba21)),
                OCC_TYPE_FLORA_21B => h.flora_occupant_summary_info(self, &mut title),
                _ => {}
            },
        }
        if self.terrain_query_enabled.get() != 0 {
            if title.as_str().is_empty() {
                set_text(&mut title, "Terrain");
            }
            let x = f32::from_bits(self.last_pos_x_bits().cast_unsigned());
            let y = f32::from_bits(self.last_pos_y_bits().cast_unsigned());
            let z = f32::from_bits(self.last_pos_z_bits().cast_unsigned());
            let line = format!(
                "x={} y={} z={}\ncell x={} cell z={}",
                c_fmt_1f_21b(f64::from(x)),
                c_fmt_1f_21b(f64::from(y)),
                c_fmt_1f_21b(f64::from(z)),
                cvtt_i32_07b(x * 0.0625),
                cvtt_i32_07b(z * 0.0625)
            );
            let mut s = text.as_str().to_string();
            if !s.is_empty() {
                s.push('\n');
            }
            s.push_str(&line);
            set_text(&mut text, &s);
        }
        let tip = self.tip.borrow().clone();
        match tip {
            Some(t) if icon != 0 => {
                let key = |i: u32| PersistResourceKey {
                    type_id: QUERY_TIP_ICON_TYPE,
                    group_id: QUERY_TIP_ICON_GROUP,
                    instance_id: i,
                };
                let buf = h.sl_buffer(&key(icon));
                t.set_background_image(buf.as_ref(), 12, 10);
                if meter == 0 {
                    t.set_icon_meter(None, 0, 0.0);
                } else {
                    let b2 = h.sl_buffer(&key(meter));
                    t.set_icon_meter(b2.as_ref(), 5, level);
                    drop(b2);
                }
                h.set_tip(self, &title, &text);
                self.view3d().clear_cursor_text(QUERY_CURSOR_TEXT);
                drop(buf);
            }
            tip => {
                if let Some(t) = tip {
                    t.as_igz_win().expect("cISC4WinCalloutBox::AsIGZWin (the original does not test)").hide_window();
                }
                let view = self.base.view3d.borrow().clone();
                if let Some(v) = view {
                    v.set_cursor_text(QUERY_CURSOR_TEXT, 0, Some(&title), Some(&text), View3DWin_CursorTextIcon(0));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests_describe_pick;

#[cfg(test)]
mod tests_make_route_path;

// ---- P-tools: the tool as a COM object (ViewInputControlInterface vtable) ----

impl ::av_iface::Object for ViewInputControlQuery {
    // Answers the unknown and view input control interface queries by returning `this` with a reference added (the legacy `query_interface`).
    // Does not answer the message target interface query, since this crate has no message target face.
    framework::interfaces! { ViewInputControlQuery {
        dyn ::av_iface::Object,
        dyn ::av_iface::ViewInputControlInterface,
    } }
    // AddRef / Release / RefCount: the count is behaviour (its last Release acts)
    fn count_op(&self, op: framework::refcount::Op) -> u32 {
        match op {
            framework::refcount::Op::AddRef => self.base.add_ref(),
            framework::refcount::Op::Release => self.base.release_with(|| {
                self.base.final_release_with(|| ::av_iface::ViewInputControlInterface::shutdown(self))
            }),
            framework::refcount::Op::Get => self.base.ref_count.get(),
        }
    }
}

/// ViewInputControlInterface of `ViewInputControlQuery`: the class's own overrides, the rest from ViewInputControl.
impl ::av_iface::ViewInputControlInterface for ViewInputControlQuery {
    fn init(&self) -> bool {
        ViewInputControlQuery::init(&self.me_rc())
    }
    fn shutdown(&self) -> bool {
        ViewInputControlQuery::shutdown(self)
    }
    fn get_id(&self) -> u32 {
        ::av_iface::ViewInputControlInterface::get_id(&self.base)
    }
    fn set_id(&self, id: u32) {
        ::av_iface::ViewInputControlInterface::set_id(&self.base, id);
    }
    fn get_cursor(&self) -> Option<::std::rc::Rc<dyn ::av_iface::CursorInterface>> {
        ::av_iface::ViewInputControlInterface::get_cursor(&self.base)
    }
    fn set_cursor(&self, cursor: Option<&::std::rc::Rc<dyn ::av_iface::CursorInterface>>) {
        ::av_iface::ViewInputControlInterface::set_cursor(&self.base, cursor);
    }
    fn set_cursor_by_id(&self, cursor_id: u32) {
        ::av_iface::ViewInputControlInterface::set_cursor_by_id(&self.base, cursor_id);
    }
    fn set_window(&self, win: Option<&::std::rc::Rc<dyn ::av_iface::WinInterface>>) {
        ::av_iface::ViewInputControlInterface::set_window(&self.base, win);
    }
    fn is_self_scrolling_view(&self) -> bool {
        ::av_iface::ViewInputControlInterface::is_self_scrolling_view(&self.base)
    }
    fn should_stack(&self) -> bool {
        ViewInputControlQuery::should_stack(self)
    }
    fn on_character(&self, character: i8) -> bool {
        ::av_iface::ViewInputControlInterface::on_character(&self.base, character)
    }
    fn on_key_down(&self, vkey: u32, modifiers: u32) -> bool {
        ViewInputControlQuery::on_key_down(self, vkey, modifiers)
    }
    fn on_key_up(&self, vkey: u32, modifiers: u32) -> bool {
        ::av_iface::ViewInputControlInterface::on_key_up(&self.base, vkey, modifiers)
    }
    fn on_mouse_down_l(&self, x: i32, y: i32, modifiers: u32) -> bool {
        ViewInputControlQuery::on_mouse_down_l(self, x, y, modifiers)
    }
    fn on_mouse_down_r(&self, x: i32, y: i32, modifiers: u32) -> bool {
        ::av_iface::ViewInputControlInterface::on_mouse_down_r(&self.base, x, y, modifiers)
    }
    fn on_mouse_up_l(&self, x: i32, y: i32, modifiers: u32) -> bool {
        ViewInputControlQuery::on_mouse_up_l(self, x, y, modifiers)
    }
    fn on_mouse_up_r(&self, x: i32, y: i32, modifiers: u32) -> bool {
        ::av_iface::ViewInputControlInterface::on_mouse_up_r(&self.base, x, y, modifiers)
    }
    fn on_mouse_move(&self, x: i32, y: i32, modifiers: u32) -> bool {
        ViewInputControlQuery::on_mouse_move(&self.me_rc(), x, y, modifiers)
    }
    fn on_mouse_wheel(&self, x: i32, y: i32, modifiers: u32, wheel_delta: i32) -> bool {
        ::av_iface::ViewInputControlInterface::on_mouse_wheel(&self.base, x, y, modifiers, wheel_delta)
    }
    fn on_mouse_exit(&self) -> bool {
        ViewInputControlQuery::on_mouse_exit(self)
    }
    fn activate(&self) {
        ::av_iface::ViewInputControlInterface::activate(&self.base);
    }
    fn deactivate(&self) {
        ::av_iface::ViewInputControlInterface::deactivate(&self.base);
    }
    fn am_capturing(&self) -> bool {
        ::av_iface::ViewInputControlInterface::am_capturing(&self.base)
    }
}

// F14: the SetOrGet* functions of the control value table that were still missing.

/// General rating text GUIDs for grades 0, 1 and 2: the LTEXT (group 0xea5524eb) of a `GetSubjective`* grade.
pub const GENERAL_RATING_STRING_GUIDS: [u32; 3] = [0x4a5f_e266, 0x0a5f_e260, 0xaa5f_e249];
/// Commute rating text GUIDs.
pub const COMMUTE_RATING_STRING_GUIDS: [u32; 3] = [0xaa71_fae3, 0x6a71_fadc, 0x0a71_fad3];
/// The four school control IDs.
pub const SCHOOL_CONTROL_ID_ARRAY: [u32; 4] = [0x101a, 0x101b, 0x101d, 0x101f];
/// The hospital control IDs; the last two entries are zero.
pub const HOSPITAL_CONTROL_ID_ARRAY: [u32; 4] = [0x1023, 0x1024, 0, 0];
/// LTEXT (group 0xea5524eb) shown as the commute of a residential lot whose `GetVacateReason` is 4, loaded with instance 0x0a71fad3 and index 0.
pub const COMMUTE_NO_JOB_TEXT: u32 = 0x0a71_fad3;
/// The goofy-stat property used by `SetOrGetOccupantGoofyStat`.
pub const PROP_OCCUPANT_GOOFY_STAT: u32 = 0xaa60_e745;

/// The slider value of the *`LocalFunding` / *`LocalStaffFunding` sets:
/// `(int)bits(pct * 100.0f + 12582912.0f) - 0x4b400000` (`mulss 100.0f`, `addss 1.5*2^23`,
/// `addl $0xb4c00000`): the float rounding trick of the original (nearest, ties to even, for
/// |x| < 2^22).
pub fn funding_slider_value(pct: f32) -> i32 {
    (pct * 100.0f32 + 12_582_912.0f32).to_bits().wrapping_add(0xb4c0_0000).cast_signed()
}

/// The cell an airport/seaport occupant's set-or-get functions pass on: the (x1, y1) corner of the
/// occupant's bounding city cells, as the airport air traffic volume does.
fn occupant_cell_f14(o: &dyn OccupantInterface) -> (i32, i32) {
    let mut r = GridRect::<i32>::default();
    o.get_bounding_city_cells(&mut r);
    (r.x1, r.y1)
}

impl ViewInputControlQuery {
    /// Fire station local funding slider getter and setter.
    /// Get: scales the slider value by 0.01 and passes it to `SetStationFunding`. Set: calls `GetStationFunding` (money and percentage start at 0), then sets the slider with the rounded percentage, the sign-extended money, this function as the source, and no IDs. Always returns true.
    /// Money is 0 when `GetStationFunding` leaves it untouched, rather than an uninitialized value.
    pub fn set_or_get_fire_station_local_funding(
        win: &dyn WinInterface,
        id: u32,
        set: bool,
        occ: Option<&Rc<dyn OccupantInterface>>,
    ) -> bool {
        let sim = ctx().fire_protection_sim();
        let mut money = 0i32;
        if !set {
            money = Self::slider_control_value(Some(win), id).unwrap_or(0);
            sim.set_station_funding(occ, &Percentage(money.to_f32_lossy() * 0.01f32));
            return true;
        }
        let mut pct = Percentage(0.0);
        sim.get_station_funding(occ, Some(&mut money), Some(&mut pct));
        Self::set_slider_control_value(
            Some(win),
            id,
            1,
            0,
            funding_slider_value(pct.0),
            i64::from(money),
            None,
            Some(SliderFunction::FireStationLocalFunding),
            None,
        );
        true
    }

    /// Police station local funding; same as the fire station version, but uses the police station simulation.
    pub fn set_or_get_police_station_local_funding(
        win: &dyn WinInterface,
        id: u32,
        set: bool,
        occ: Option<&Rc<dyn OccupantInterface>>,
    ) -> bool {
        let sim = ctx().police_sim();
        let mut money = 0i32;
        if !set {
            money = Self::slider_control_value(Some(win), id).unwrap_or(0);
            sim.set_station_funding(occ, &Percentage(money.to_f32_lossy() * 0.01f32));
            return true;
        }
        let mut pct = Percentage(0.0);
        sim.get_station_funding(occ, Some(&mut money), Some(&mut pct));
        Self::set_slider_control_value(
            Some(win),
            id,
            1,
            0,
            funding_slider_value(pct.0),
            i64::from(money),
            None,
            Some(SliderFunction::PoliceStationLocalFunding),
            None,
        );
        true
    }

    /// Delegates directly to `SetOrGetOccupantCost`.
    pub fn set_or_get_park_maintenance_cost(
        win: &dyn WinInterface,
        id: u32,
        set: bool,
        occ: Option<&Rc<dyn OccupantInterface>>,
    ) -> bool {
        Self::set_or_get_occupant_cost(win, id, set, occ)
    }

    /// Airport occupant noise pollution: returns false with no occupant; otherwise delegates to `SetOrGetAirportNoisePollution` at the occupant's cell.
    pub fn set_or_get_airport_occupant_noise_pollution(
        win: &dyn WinInterface,
        id: u32,
        set: bool,
        occ: Option<&Rc<dyn OccupantInterface>>,
    ) -> bool {
        let Some(o) = occ else { return false };
        let (x, z) = occupant_cell_f14(&**o);
        Self::set_or_get_airport_noise_pollution(win, id, set, x, z)
    }

    /// Airport occupant lost luggage: returns false with no occupant; otherwise makes an additional occupant call before `SetOrGetAirportLostLuggage`, which ignores the cell.
    pub fn set_or_get_airport_occupant_lost_luggage(
        win: &dyn WinInterface,
        id: u32,
        set: bool,
        occ: Option<&Rc<dyn OccupantInterface>>,
    ) -> bool {
        let Some(o) = occ else { return false };
        let (x, z) = occupant_cell_f14(&**o);
        Self::set_or_get_airport_lost_luggage(win, id, set, x, z)
    }

    pub fn set_or_get_airport_occupant_maintenance_cost(
        win: &dyn WinInterface,
        id: u32,
        set: bool,
        occ: Option<&Rc<dyn OccupantInterface>>,
    ) -> bool {
        let Some(o) = occ else { return false };
        let (x, z) = occupant_cell_f14(&**o);
        Self::set_or_get_airport_maintenance_cost(win, id, set, x, z)
    }

    pub fn set_or_get_airport_occupant_usage(
        win: &dyn WinInterface,
        id: u32,
        set: bool,
        occ: Option<&Rc<dyn OccupantInterface>>,
    ) -> bool {
        let Some(o) = occ else { return false };
        let (x, z) = occupant_cell_f14(&**o);
        Self::set_or_get_airport_usage(win, id, set, x, z)
    }

    pub fn set_or_get_airport_occupant_capacity(
        win: &dyn WinInterface,
        id: u32,
        set: bool,
        occ: Option<&Rc<dyn OccupantInterface>>,
    ) -> bool {
        let Some(o) = occ else { return false };
        let (x, z) = occupant_cell_f14(&**o);
        Self::set_or_get_airport_capacity(win, id, set, x, z)
    }

    pub fn set_or_get_seaport_occupant_usage(
        win: &dyn WinInterface,
        id: u32,
        set: bool,
        occ: Option<&Rc<dyn OccupantInterface>>,
    ) -> bool {
        let Some(o) = occ else { return false };
        let (x, z) = occupant_cell_f14(&**o);
        Self::set_or_get_seaport_usage(win, id, set, x, z)
    }

    pub fn set_or_get_seaport_occupant_capacity(
        win: &dyn WinInterface,
        id: u32,
        set: bool,
        occ: Option<&Rc<dyn OccupantInterface>>,
    ) -> bool {
        let Some(o) = occ else { return false };
        let (x, z) = occupant_cell_f14(&**o);
        Self::set_or_get_seaport_capacity(win, id, set, x, z)
    }

    pub fn set_or_get_seaport_occupant_maintenance_cost(
        win: &dyn WinInterface,
        id: u32,
        set: bool,
        occ: Option<&Rc<dyn OccupantInterface>>,
    ) -> bool {
        let Some(o) = occ else { return false };
        let (x, z) = occupant_cell_f14(&**o);
        Self::set_or_get_seaport_maintenance_cost(win, id, set, x, z)
    }

    /// Shared logic for the school and hospital local funding sliders. Fetches the school or hospital query data; if that fails, returns false. Staff percentage and money are the first field, bus or ambulance percentage and money the second.
    /// Get: scales the slider value by 0.01 into the chosen percentage and passes both percentages to `SetOccupantFundingPercentages`. Set: sets the slider with the rounded percentage, zero-extended money, this caller as function, and the IDs. Returns true.
    #[allow(clippy::too_many_arguments)]
    fn local_funding_f14(
        win: &dyn WinInterface,
        id: u32,
        set: bool,
        occ: Option<&Rc<dyn OccupantInterface>>,
        school: bool,
        staff: bool,
        func: SliderFunction,
        ids: Option<&[u32]>,
    ) -> bool {
        let rs = ctx().residential_sim();
        // The same zeroing as the original (the string and several other fields); the rest is 0.
        let mut q = empty_query_09b();
        let ok = if school { rs.get_school_query_data(occ, &mut q) } else { rs.get_hospital_query_data(occ, &mut q) };
        if !ok {
            return false;
        }
        if !set {
            let v = Self::slider_control_value(Some(win), id).unwrap_or(0);
            let p = v.to_f32_lossy() * 0.01f32;
            if staff {
                q.budget_factor_40 = p;
            } else {
                q.budget_factor_48 = p;
            }
            rs.set_occupant_funding_percentages(
                occ,
                &Percentage(q.budget_factor_40),
                &Percentage(q.budget_factor_48),
                school,
            );
            return true;
        }
        let (pct, money) =
            if staff { (q.budget_factor_40, q.budget_value_44) } else { (q.budget_factor_48, q.budget_value_4c) };
        Self::set_slider_control_value(
            Some(win),
            id,
            1,
            0,
            funding_slider_value(pct),
            u64::from(money).cast_signed(),
            None,
            Some(func),
            ids,
        );
        true
    }

    /// School local staff funding; see [`Self::local_funding_f14`], using the school control IDs.
    pub fn set_or_get_school_local_staff_funding(
        win: &dyn WinInterface,
        id: u32,
        set: bool,
        occ: Option<&Rc<dyn OccupantInterface>>,
    ) -> bool {
        Self::local_funding_f14(
            win,
            id,
            set,
            occ,
            true,
            true,
            SliderFunction::SchoolLocalStaffFunding,
            Some(&SCHOOL_CONTROL_ID_ARRAY),
        )
    }

    /// School local bus funding; passes no control IDs.
    pub fn set_or_get_school_local_bus_funding(
        win: &dyn WinInterface,
        id: u32,
        set: bool,
        occ: Option<&Rc<dyn OccupantInterface>>,
    ) -> bool {
        Self::local_funding_f14(win, id, set, occ, true, false, SliderFunction::SchoolLocalBusFunding, None)
    }

    /// Hospital local staff funding; uses the hospital control IDs.
    pub fn set_or_get_hospital_local_staff_funding(
        win: &dyn WinInterface,
        id: u32,
        set: bool,
        occ: Option<&Rc<dyn OccupantInterface>>,
    ) -> bool {
        Self::local_funding_f14(
            win,
            id,
            set,
            occ,
            false,
            true,
            SliderFunction::HospitalLocalStaffFunding,
            Some(&HOSPITAL_CONTROL_ID_ARRAY),
        )
    }

    pub fn set_or_get_hospital_local_ambulance_funding(
        win: &dyn WinInterface,
        id: u32,
        set: bool,
        occ: Option<&Rc<dyn OccupantInterface>>,
    ) -> bool {
        Self::local_funding_f14(win, id, set, occ, false, false, SliderFunction::HospitalLocalAmbulanceFunding, None)
    }

    /// Museum exhibit tickets available: delegates directly to `SetOrGetSchoolDeskCount`.
    pub fn set_or_get_museum_exhibit_tickets_available(
        win: &dyn WinInterface,
        id: u32,
        set: bool,
        occ: Option<&Rc<dyn OccupantInterface>>,
    ) -> bool {
        Self::set_or_get_school_desk_count(win, id, set, occ)
    }

    /// Waste-to-energy percent capacity: delegates to `SetOrGetPowerPlantPercentCapacity`.
    pub fn set_or_get_waste_to_energy_percent_capacity(
        win: &dyn WinInterface,
        id: u32,
        set: bool,
        occ: Option<&Rc<dyn OccupantInterface>>,
    ) -> bool {
        Self::set_or_get_power_plant_percent_capacity(win, id, set, occ)
    }

    /// Waste-to-energy current power output capacity: delegates to `SetOrGetPowerPlantCurrentPowerOutputCapacity`.
    pub fn set_or_get_waste_to_energy_current_power_output_capacity(
        win: &dyn WinInterface,
        id: u32,
        set: bool,
        occ: Option<&Rc<dyn OccupantInterface>>,
    ) -> bool {
        Self::set_or_get_power_plant_current_power_output_capacity(win, id, set, occ)
    }

    pub fn set_or_get_waste_to_energy_power_used(
        win: &dyn WinInterface,
        id: u32,
        set: bool,
        occ: Option<&Rc<dyn OccupantInterface>>,
    ) -> bool {
        Self::set_or_get_power_plant_power_used(win, id, set, occ)
    }

    pub fn set_or_get_waste_to_energy_cost_per_unit(
        win: &dyn WinInterface,
        id: u32,
        set: bool,
        occ: Option<&Rc<dyn OccupantInterface>>,
    ) -> bool {
        Self::set_or_get_power_plant_cost_per_unit(win, id, set, occ)
    }

    /// Power plant local funding. Get: scales the slider value by 0.01 and passes it to `SetPowerPlantFundingPercentage`; returns true. Set: gets the funding percentage and `GetMonthlyPowerGenerationCost` (each with failure flag false), then returns the slider's result.
    pub fn set_or_get_power_plant_local_funding(
        win: &dyn WinInterface,
        id: u32,
        set: bool,
        occ: Option<&Rc<dyn OccupantInterface>>,
    ) -> bool {
        let sim = ctx().power_sim();
        if !set {
            let v = Self::slider_control_value(Some(win), id).unwrap_or(0);
            sim.set_power_plant_funding_percentage(occ, &Percentage(v.to_f32_lossy() * 0.01f32));
            return true;
        }
        let mut pct = Percentage(0.0);
        if !sim.get_power_plant_funding_percentage(occ, &mut pct) {
            return false;
        }
        let mut cost = 0i64;
        if !sim.get_monthly_power_generation_cost(occ, &mut cost) {
            return false;
        }
        Self::set_slider_control_value(
            Some(win),
            id,
            1,
            0,
            funding_slider_value(pct.0),
            cost,
            None,
            Some(SliderFunction::PowerPlantLocalFunding),
            None,
        )
    }

    /// Shared logic for the RCI rating texts. With no occupant or in get mode, returns true. Otherwise gets the subjective rating string for `rating` using `GENERAL_RATING_STRING_GUIDS` into an empty string, sets it as static control text, and returns true.
    fn rci_rating_f14(
        win: &dyn WinInterface,
        id: u32,
        set: bool,
        occ: Option<&Rc<dyn OccupantInterface>>,
        rating: fn(&::av_sim::growth_developer::GrowthDeveloper, i32, i32, &mut i32) -> i32,
    ) -> bool {
        if occ.is_none() || !set {
            return true;
        }
        let mut s = EngineString::new();
        Self::get_subjective_occupant_rating_string(occ, rating, &GENERAL_RATING_STRING_GUIDS, &mut s);
        Self::set_static_control_text(Some(win), id, s.as_str());
        true
    }

    pub fn set_or_get_rci_building_pollution(
        win: &dyn WinInterface,
        id: u32,
        set: bool,
        occ: Option<&Rc<dyn OccupantInterface>>,
    ) -> bool {
        Self::rci_rating_f14(win, id, set, occ, get_subjective_pollution)
    }

    pub fn set_or_get_rci_building_garbage(
        win: &dyn WinInterface,
        id: u32,
        set: bool,
        occ: Option<&Rc<dyn OccupantInterface>>,
    ) -> bool {
        Self::rci_rating_f14(win, id, set, occ, get_subjective_garbage)
    }

    pub fn set_or_get_rci_building_crime(
        win: &dyn WinInterface,
        id: u32,
        set: bool,
        occ: Option<&Rc<dyn OccupantInterface>>,
    ) -> bool {
        Self::rci_rating_f14(win, id, set, occ, get_subjective_crime_level)
    }

    pub fn set_or_get_rci_building_traffic(
        win: &dyn WinInterface,
        id: u32,
        set: bool,
        occ: Option<&Rc<dyn OccupantInterface>>,
    ) -> bool {
        Self::rci_rating_f14(win, id, set, occ, get_subjective_traffic_level)
    }

    /// Residential building education quality: the school grade.
    pub fn set_or_get_residential_building_eq(
        win: &dyn WinInterface,
        id: u32,
        set: bool,
        occ: Option<&Rc<dyn OccupantInterface>>,
    ) -> bool {
        Self::rci_rating_f14(win, id, set, occ, get_subjective_school_grade)
    }

    /// Residential building health quality: the hospital grade.
    pub fn set_or_get_residential_building_hq(
        win: &dyn WinInterface,
        id: u32,
        set: bool,
        occ: Option<&Rc<dyn OccupantInterface>>,
    ) -> bool {
        Self::rci_rating_f14(win, id, set, occ, get_subjective_hospital_grade)
    }

    /// Residential commute text. With no occupant or in get mode, returns true. For a lot from the lot manager whose `GetVacateReason` is 4, uses LTEXT 0x0a71fad3; otherwise (or with no lot) uses `GetSubjectiveTripLength` with `COMMUTE_RATING_STRING_GUIDS`. Sets static control text and returns true.
    pub fn set_or_get_residential_building_commute(
        win: &dyn WinInterface,
        id: u32,
        set: bool,
        occ: Option<&Rc<dyn OccupantInterface>>,
    ) -> bool {
        if occ.is_none() || !set {
            return true;
        }
        let mut s = EngineString::new();
        let lot = ctx().lot_manager().get_occupant_lot(occ);
        match lot {
            Some(l) if l.get_vacate_reason().0 == 4 => {
                if let Some(t) = crate::app_statics::load_string(R9_TEXT_GROUP, COMMUTE_NO_JOB_TEXT) {
                    set_text(&mut s, &t);
                }
            }
            _ => Self::get_subjective_occupant_rating_string(
                occ,
                get_subjective_trip_length,
                &COMMUTE_RATING_STRING_GUIDS,
                &mut s,
            ),
        }
        Self::set_static_control_text(Some(win), id, s.as_str());
        true
    }

    /// Occupant goofy stat: converts the occupant to a property holder (the occupant is not null-checked) and passes it to `SetOrGetGoofyStat` with `PROP_OCCUPANT_GOOFY_STAT`.
    pub fn set_or_get_occupant_goofy_stat(
        win: &dyn WinInterface,
        id: u32,
        set: bool,
        occ: Option<&Rc<dyn OccupantInterface>>,
    ) -> bool {
        let h = occ.expect("cISC4Occupant* (the original does not test)").as_property_holder();
        Self::set_or_get_goofy_stat(win, id, set, h.as_ref(), PROP_OCCUPANT_GOOFY_STAT)
    }
}

#[cfg(test)]
mod tests_table_entries;

#[cfg(test)]
mod tests_transit_rules;

#[cfg(test)]
mod state_tests {
    use super::*;

    #[test]
    fn state_is_send_and_sync() {
        fn ok<T: Send + Sync>() {}
        ok::<QueryControlState>();
    }

    #[test]
    fn accessor_round_trips_do_not_double_borrow() {
        let s = ViewInputControlQuery::new(EQueryType::default(), 0);
        s.put_tip_enabled(1);
        assert_eq!(s.tip_enabled(), 1);
        s.put_query_rect([1, 2, 3, 4]);
        assert_eq!(s.query_rect(), [1, 2, 3, 4]);
        s.put_last_pos_x_bits(s.last_pos_x_bits() + 1);
        assert_eq!(s.last_pos_x_bits(), 1);
    }
}
