//! Decal filter and label tool, ported from the game view input control. The occupant filter base and its macro live in `view_input_control_query.rs`.
//! The `ViewInputControlInterface` slots are inherent methods rather than interface slots.
//! The cell-center conversion takes extra float arguments that are not read.

use av_iface::prelude::ctx;
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use ::av_lib::view_input_control::ViewInputControl;
use av_iface::sl;
use av_win::controls::text_edit::{IID_IGZWINTEXTEDIT, WinTextEditInterface, as_text_edit};
use av_win::win::{WinMessageFilter, handle_of};
use av_win::{Message, WinRef};
use framework::string::EngineString;

use av_iface::iface::ResourceKey;

use av_iface::*;
use framework::cast::*;

use crate::view_input_control_query::{OCCUPANT_TYPE_PROP, OccupantFilter, occ_ref};

/// DecalFilter (sizeof 0x18).
#[derive(Default)]
pub struct DecalFilter {
    pub base: OccupantFilter,
}
::av_lib::occupant_filter_com!(DecalFilter, base, into_rc);

// The filter's destructor does nothing.

impl OccupantFilterInterface for DecalFilter {
    /// Includes an occupant only if it is a text decal occupant.
    fn is_occupant_included(&self, occupant: Option<&Rc<dyn OccupantInterface>>) -> bool {
        let occ = occ_ref(occupant);
        if occ.get_type() != OCCUPANT_TYPE_PROP {
            return false;
        }
        occ.as_text_decal_occupant().is_some()
    }
    framework::delegate! { to self.base;
        fn is_occupant_type_included(&self, occupant_type: u32) -> bool;
        fn is_property_holder_included(&self, holder: Option<&Rc<dyn PropertyHolderInterface>>) -> bool;
    }
}

/// Sets the tool's ID and cursor on init.
pub const LABEL_TOOL_ID: u32 = 0x8b3ce416;
pub const LABEL_TOOL_CURSOR_ID: u32 = 0xeb72fef4;
/// Offset (x, z) applied for each of the four edges.
pub const AVENUE_EDGE_OFFSET: [[f32; 2]; 4] = [[-8.0, 0.0], [0.0, -8.0], [8.0, 0.0], [0.0, 8.0]];
/// Corner offsets; only two of their floats are used.
const OFF_A80: [f32; 2] = [8.0, -8.0];
const OFF_A90: [f32; 2] = [8.0, 8.0];
const OFF_AA0: [f32; 2] = [-8.0, -8.0];
const OFF_AB0: [f32; 2] = [-8.0, 8.0];

/// Group ID of the label dialog.
const LABEL_DIALOG_GROUP: u32 = 0x96a0_06b0;
const LABEL_DIALOG_INSTANCE: u32 = 0x6b70_4690;
const LABEL_DIALOG_ID: u32 = 0x8a8d_fcf5;
/// ID of the dialog's text field.
const LABEL_EDIT_ID: u32 = 0xaa41_49bf;
/// ID of the dialog's OK button.
const LABEL_OK: u32 = 0x8a8d_fd4e;
const LABEL_CANCEL: u32 = 0x8a8d_fd4a;
const LABEL_BUTTON_6BA18178: u32 = 0x6ba1_8178;
/// Button Message: type 3, p1 0x287259f6 (64-bit comparisons); the end of the modal is type 15.
const MSG_BUTTON: u32 = 3;
const MSG_BUTTON_P1: u64 = 0x2872_59f6;
const MSG_END_MODAL: u32 = 15;
/// O tipo `KeyDown` dentro do envelope 26 e a tecla Enter.
const MSG_KEY_DOWN: u64 = 4;
const KEY_RETURN: u64 = 13;

/// The 3D view window, used as the dialog's parent; the label dialog does not check it for null.
fn view3d_win() -> WinRef {
    ctx().view3d_win()
}

impl WinMessageFilter for ViewInputControlLabelTool {
    /// Message handler for the label dialog.
    fn do_message(&self, win: Option<&WinRef>, msg: &mut Message) -> bool {
        ViewInputControlLabelTool::do_message(self, win, msg)
    }
}

/// ViewInputControlLabelTool.
pub struct ViewInputControlLabelTool {
    /// `ViewInputControl`, the base input control.
    pub base: ViewInputControl,
    pub drag_state: Cell<u32>,
    /// The selected label, held by a new reference.
    pub selection: RefCell<Option<Rc<dyn TextDecalOccupantInterface>>>,
    pub drag_offset_xy: Cell<u64>,
    /// The constructor sets these to 0 and 1.
    pub drag_offset_z: Cell<u32>,
    pub orientation: Cell<u32>,
    /// The object itself as an `WinMessageFilter`, which the label edit UI hangs on the dialog window;
    /// set by whoever creates the `Rc`.
    /// Self handle (COM pass 3): `message_filter(&self)` hands the tool out from `&self`, where no `Rc` reaches.
    pub me: RefCell<Weak<ViewInputControlLabelTool>>,
}

impl Default for ViewInputControlLabelTool {
    fn default() -> Self {
        Self::new()
    }
}

impl ViewInputControlLabelTool {
    /// Constructs the tool with no selection, state 0, orientation 1, and other fields zeroed.
    pub fn new() -> Self {
        Self {
            base: ViewInputControl::new(),
            drag_state: Cell::new(0),
            selection: RefCell::new(None),
            drag_offset_xy: Cell::new(0),
            drag_offset_z: Cell::new(0),
            orientation: Cell::new(1),
            me: RefCell::new(Weak::new()),
        }
    }

    /// Releases the selection without clearing it, then runs the base destructor.
    pub fn drop_d2(&self) {
        let o = self.selection.borrow_mut().take();
        drop(o);
    }

    /// Sets the tool ID and cursor, turns on signs and labels in the developer properties (no null check), then runs the base init.
    pub fn init(&self) -> bool {
        if self.base.initialized.get() {
            return true;
        }
        self.base.id.set(LABEL_TOOL_ID);
        self.base.cursor_id.set(LABEL_TOOL_CURSOR_ID);
        ctx().prop_developer().show_signs_and_labels(true);
        self.base.init();
        true
    }

    /// Sets a new selection. The new label gets alpha 0.7 and the old one alpha 0.5.
    /// References are swapped: the new one gains a reference and the old one releases it.
    pub fn set_selection(&self, p: Option<&Rc<dyn TextDecalOccupantInterface>>) {
        let ptr = |o: Option<&Rc<dyn TextDecalOccupantInterface>>| o.map(|r| Rc::as_ptr(r).cast::<u8>());
        if ptr(self.selection.borrow().as_ref()) == ptr(p) {
            return;
        }
        if let Some(p) = p {
            p.set_alpha(0.7);
        }
        let old = self.selection.borrow().clone();
        if let Some(o) = &old {
            o.set_alpha(0.5);
        }
        if ptr(old.as_ref()) == ptr(p) {
            return;
        }
        *self.selection.borrow_mut() = p.cloned();
        drop(old);
    }

    /// Finds the first occupant at the position that passes a decal filter and returns it as a text decal, with an added reference.
    pub fn get_decal_occupant_at(&self, pos: &Vector3) -> Option<Rc<dyn TextDecalOccupantInterface>> {
        let filter: Rc<dyn OccupantFilterInterface> = DecalFilter::default().into_rc();
        let om = ctx().occupant_manager();
        let mut occ: Option<Rc<dyn OccupantInterface>> = None;
        om.get_first_occupant_by_position_filter(&mut occ, pos.x, pos.z, Some(&filter));

        occ.as_ref().and_then(|o| o.as_text_decal_occupant())
    }

    /// Without a label, returns true.
    /// Otherwise opens a label dialog parented to the 3D view window (without a window, returns true), using this tool as its filter.
    /// Copies the label's text into the dialog's text field, selects all of it and limits it to 32 characters.
    /// Runs the dialog modally, focusing the main window first. Cancel returns false. OK copies the field's text into the label and returns whether the text is non-empty. Any other result returns true.
    /// Afterwards focus returns to the 3D view window, the dialog is shut down and released.
    pub fn do_edit_label_ui(&self, p: Option<&Rc<dyn TextDecalOccupantInterface>>) -> bool {
        let Some(p) = p else { return true };
        let key = ResourceKey { type_id: 0, group_id: LABEL_DIALOG_GROUP, instance_id: LABEL_DIALOG_INSTANCE };
        let view = view3d_win();
        let Some(w) = crate::app_statics::create_window_from_script_key(&key, &view, LABEL_DIALOG_ID) else {
            return true;
        };
        let wm = av_win::services::wm().expect("RZ::WM()");
        w.add_message_filter(self.message_filter());
        if let Some(c) = w.get_child_as(LABEL_EDIT_ID, IID_IGZWINTEXTEDIT) {
            let t = as_text_edit(&*c).expect("GetChildAs devolveu o cIGZWinTextEdit");
            let mut s = EngineString::new();
            p.get_text(&mut s);
            t.set_text_string(s.as_str(), false);
            t.set_selection(0, s.strlen().trunc::<u32>());
            t.set_maximum_text_to_allow(32);
        }
        wm.set_focus(wm.get_main_window().as_ref());
        let r = wm.do_modal_win(&w);
        let mut res = true;
        if r == LABEL_CANCEL {
            res = false;
        } else if r == LABEL_OK
            && let Some(c) = w.get_child_as(LABEL_EDIT_ID, IID_IGZWINTEXTEDIT)
        {
            let t = as_text_edit(&*c).expect("GetChildAs devolveu o cIGZWinTextEdit");
            let mut s = EngineString::from_str(&t.get_text_string());
            res = s.strlen() != 0;
            p.set_text(&mut s);
        }
        wm.set_focus(Some(&view));
        w.shutdown();
        drop(w);
        res
    }

    /// `me` (o `WinMessageFilter`) como `Rc`.
    fn message_filter(&self) -> Rc<dyn WinMessageFilter> {
        self.me.borrow().upgrade().expect("cSC4ViewInputControlLabelTool dentro de um Rc (me)")
    }

    /// Starts with orientation 1. Finds the cell at the position and the avenue there; if there is none, returns unchanged.
    /// Checks each of the cell's four edge flags: the type is the low two bits, and bits 0 and 2 are tested.
    /// Moves the position to the cell center, then adds the edge offset to x and z; y is unchanged.
    pub fn find_avenue_center_and_orientation(&self, pos: &mut Vector3, orient: &mut i32) {
        *orient = 1;
        let city = ctx().city();
        let (mut cx, mut cz) = (0, 0);
        city.position_to_cell(pos.x, pos.z, &mut cx, &mut cz);
        let map = ctx().traffic_network_map();
        let Some(occ) = map.find_network_occupant_by_position_of_type(Some(&*pos), 0x40, true) else { return };
        let flags = occ.get_edge_types_flag(NetworkManager_eNetworkType(6)).cast_unsigned();
        let off = avenue_offset(flags, orient);
        city.cell_center_to_position(cx, cz, &mut pos.x, &mut pos.z);
        pos.x += off[0];
        pos.y += 0.0;
        pos.z += off[1];
    }

    /// Starts with orientation 1. Finds the cell and its road network piece; if there is a piece, its type is road (0) or otherwise 3, with street (10) and rail (1) checked via type test.
    /// An edge counts when its low three bits are non-zero and, OR-ed with 2, equal 3.
    /// Moves the position to the cell center, then adds the edge offset to x and z; y is unchanged.
    pub fn find_road_center_and_orientation(&self, pos: &mut Vector3, orient: &mut i32) {
        *orient = 1;
        let city = ctx().city();
        let (mut cx, mut cz) = (0, 0);
        city.position_to_cell(pos.x, pos.z, &mut cx, &mut cz);
        let map = ctx().traffic_network_map();
        let (mut dx, mut dz) = (0.0f32, 0.0f32);
        if let Some(occ) = map.find_network_occupant_of_type(cx, cz, 0x40b, false) {
            let t0 = if occ.is_of_type(NetworkManager_eNetworkType(0)) { 0 } else { 3 };
            let t10 = if occ.is_of_type(NetworkManager_eNetworkType(10)) { 10 } else { t0 };
            let t = if occ.is_of_type(NetworkManager_eNetworkType(1)) { 1 } else { t10 };
            let flags = occ.get_edge_types_flag(NetworkManager_eNetworkType(t)).cast_unsigned();
            [dx, dz] = road_offset(flags, orient);
        }
        city.cell_center_to_position(cx, cz, &mut pos.x, &mut pos.z);
        pos.x += dx;
        pos.y += 0.0;
        pos.z += dz;
    }

    /// Button messages for OK, cancel and the other dialog button: with a window, posts a close message to it and returns true.
    /// Enter on a key-down posts OK to the window and returns false.
    /// A focus message moves focus to the text field and returns true. Everything else returns false.
    pub fn do_message(&self, win: Option<&WinRef>, msg: &mut Message) -> bool {
        match msg.msg_type {
            MSG_BUTTON => {
                if msg.p1 != MSG_BUTTON_P1
                    || ![LABEL_BUTTON_6BA18178, LABEL_OK, LABEL_CANCEL].iter().any(|&b| u64::from(b) == msg.p2)
                {
                    return false;
                }
                let Some(w) = win else { return true };
                let wm = w.get_window_manager().expect("GetWindowManager (the original does not test)");
                wm.win_msg_post(MSG_END_MODAL, handle_of(Some(w)), msg.p2);
                true
            }
            av_win::msg::KEY_FILTER_PRE => {
                let Some(w) = win else { return false };
                if msg.p2 != MSG_KEY_DOWN {
                    return false;
                }
                let inner = msg.envelope_inner().expect("o envelope 26 leva a mensagem original");
                if inner.borrow().p1 != KEY_RETURN {
                    return false;
                }
                let wm = w.get_window_manager().expect("GetWindowManager (the original does not test)");
                wm.win_msg_post(MSG_END_MODAL, handle_of(Some(w)), u64::from(LABEL_OK));
                false
            }
            av_win::msg::SET_FOCUS => {
                let w = win.expect("cIGZWin (the original does not test)");
                let Some(c) = w.get_child_as(LABEL_EDIT_ID, IID_IGZWINTEXTEDIT) else { return false };
                let wm = w.get_window_manager().expect("GetWindowManager (the original does not test)");
                wm.set_focus(Some(&c));
                true
            }
            _ => false,
        }
    }
}

/// Derives the orientation and the (x, z) offset from the four edge flags.
pub fn avenue_offset(flags: u32, orient: &mut i32) -> [f32; 2] {
    let mut bit2 = [false; 4];
    let mut ty = [0u32; 4];
    let (mut odd, mut nonzero) = (0, 0);
    let mut v = flags;
    for i in 0..4 {
        bit2[i] = (v >> 2) & 1 != 0;
        ty[i] = v & 3;
        if (v.trunc::<u8>() | 2) & 3 == 3 {
            odd += 1;
        }
        if ty[i] >= 1 {
            nonzero += 1;
        }
        v >>= 8;
    }
    if odd == nonzero {
        if odd == 4 {
            *orient = 3 - i32::from(ty[0] == 1);
            return [0.0, 0.0];
        }
        if ty[0] == 1 {
            *orient = 2;
            return OFF_AA0;
        }
        if ty[0] == 3 {
            *orient = 3;
            return OFF_AB0;
        }
        if ty[2] == 3 {
            *orient = 3;
            return OFF_A80;
        }
        if ty[2] == 1 {
            *orient = 2;
            return OFF_A90;
        }
        return [0.0, 0.0];
    }
    if nonzero == 4 && odd == 2 {
        if ty[0] == 2 {
            if ty[3] == 2 {
                *orient = 2;
                return OFF_AB0;
            }
            *orient = 3;
            return OFF_AA0;
        }
        if ty[2] == 2 {
            if ty[3] == 2 {
                *orient = 3;
                return OFF_A90;
            }
            *orient = 2;
            return OFF_A80;
        }
        return [0.0, 0.0];
    }
    // addps of each kEdgeOffset with bit 2, starting from 0.
    let mut off = [0.0f32, 0.0f32];
    for i in 0..4 {
        if bit2[i] {
            off[0] += AVENUE_EDGE_OFFSET[i][0];
            off[1] += AVENUE_EDGE_OFFSET[i][1];
        }
    }
    *orient = i32::from(ty[0] == 2 || ty[2] == 2);
    off
}

/// Derives the orientation and (x, z) offset from the four edge flags. A non-empty edge counts as present; an edge of type 1 or 3 counts as special. Offsets are ±4.0.
pub fn road_offset(flags: u32, orient: &mut i32) -> [f32; 2] {
    let mut n = [false; 4];
    let mut o = [false; 4];
    let mut count = 0;
    let mut v = flags;
    for i in 0..4 {
        let e = v & 7;
        n[i] = e != 0;
        count += i32::from(n[i]);
        o[i] = (e | 2) == 3;
        v >>= 8;
    }
    if count == 1 {
        *orient = i32::from(!n[1] && !n[3]);
        return [0.0, 0.0];
    }
    if (count | 1) != 3 {
        return [0.0, 0.0];
    }
    // Applies when edges 0 and 2 are non-empty and edge 2 is not of type 1 or 3.
    if n[0] && n[2] && !o[2] {
        *orient = 1;
        return [0.0, 0.0];
    }
    if n[1] {
        if n[3] && !o[1] {
            *orient = 0;
            return [0.0, 0.0];
        }
        if n[0] && o[1] {
            *orient = 2;
            return [-4.0, -4.0];
        }
    }
    if n[2] && n[3] && o[3] {
        *orient = 2;
        return [4.0, 4.0];
    }
    if n[0] && n[3] && o[3] {
        *orient = 3;
        return [-4.0, 4.0];
    }
    if n[1] && n[2] && o[2] {
        *orient = 3;
        return [4.0, -4.0];
    }
    [0.0, 0.0]
}

/// Next orientation, indexed by current orientation and whether the key is not Home.
pub const LABEL_NEXT_ORIENTATION: [[u32; 2]; 4] = [[3, 2], [2, 3], [0, 1], [1, 0]];
/// Label sounds: `ss_post_event_data(0xea451903, id, 0, 0, 0)` on pick up (0x2c16da45)
/// and on drop (0x2c16da29).
pub const LABEL_SOUND: (u32, u32, u32) = (0xea45_1903, 0x2c16_da45, 0x2c16_da29);

/// Plays a label sound by posting the given event id to the sound system; used on mouse down and up.
fn play_label_sound(ss: &dyn sl::SndSysInterface, id: u32) {
    sl::ss_post_event_data(ss, LABEL_SOUND.0, id, 0, 0, 0);
}

/// Creates a new text decal occupant and returns it with a counted reference.
fn new_text_decal_occupant() -> Rc<dyn TextDecalOccupantInterface> {
    ::av_lib::text_decal_occupant::TextDecalOccupantObject::new()
}

/// Reads the view's rotation value from the draw context, used on mouse down.
fn draw_context_f18(dc: &DrawContext) -> u32 {
    dc.view_params.get()[5]
}

fn renderer() -> Option<Rc<dyn Render3DInterface>> {
    ctx().try_renderer()
}

impl ViewInputControlLabelTool {
    /// Clears the selection, runs the base shutdown, and returns true.
    pub fn shutdown(&self) -> bool {
        if !self.base.initialized.get() {
            return true;
        }
        self.set_selection(None);
        self.base.shutdown();
        true
    }

    /// Positions and styles the label's decal for a point. Looks up the cell, whether it has water, and any network piece.
    /// Over water: color (0.5, 0.5, 1.0), height 2. Without a network piece: color (0.5, 1.0, 0.5), height 2, using the tool's orientation.
    /// On a network piece: color (1.0, about 0.9, 0.0). With an avenue flag, uses the avenue offset and height 2. Otherwise height is 0.8 if any road flag is set, else 0.64, and the road offset is used.
    /// The chosen orientation is applied, along with color, height and position.
    pub fn update_text_decal(&self, pos: Vector3, p: Option<&Rc<dyn TextDecalOccupantInterface>>) {
        let Some(p) = p else { return };
        let mut pos = pos;
        let city = ctx().city();
        let (mut cx, mut cz) = (0i32, 0i32);
        city.position_to_cell(pos.x, pos.z, &mut cx, &mut cz);
        let water = ctx().terrain().cell_has_water(cx.cast_unsigned(), cz.cast_unsigned());
        let tnm = ctx().traffic_network_map();
        let net = tnm.find_network_occupant_of_type(cx, cz, 0x44b, false);
        let mut orient = self.orientation.get().cast_signed();
        let (color, height): ([f32; 3], f32) = if water {
            ([0.5, 0.5, 1.0], 2.0)
        } else if let Some(net) = net {
            let mut o = 0i32;
            let h = if net.has_network_flag(0x40) {
                self.find_avenue_center_and_orientation(&mut pos, &mut o);
                2.0
            } else {
                let h = if net.has_any_network_flag(0x403) { 0.8f32 } else { 0.64f32 };
                self.find_road_center_and_orientation(&mut pos, &mut o);
                h
            };
            orient = o;
            ([1.0, f32::from_bits(0x3f66_e6e7), 0.0], h)
        } else {
            ([0.5, 1.0, 0.5], 2.0)
        };
        p.set_text_color(Vector3 { x: color[0], y: color[1], z: color[2] });
        p.set_text_height(height);
        p.as_occupant().expect("AsOccupant (the original does not test)").set_position(&[pos.x, pos.y, pos.z]);
        p.set_orientation(TextDecalOccupant_TextDecalOrientation(orient.cast_unsigned()));
    }

    fn selection_position(&self, p: &dyn TextDecalOccupantInterface) -> Vector3 {
        let mut v = [0.0f32; 3];
        p.as_occupant().expect("AsOccupant (the original does not test)").get_position(&mut v);
        Vector3 { x: v[0], y: v[1], z: v[2] }
    }

    /// With a selection, End or Home advances the orientation (Home goes the other way), updates the label decal at its position and returns false.
    /// Delete with a selection in the idle state releases the selection without clearing its alpha, removes the label and returns true.
    /// Otherwise returns false.
    pub fn on_key_down(&self, vkey: u32, _modifiers: u32) -> bool {
        if vkey != 46 {
            if vkey.wrapping_sub(35) <= 1 {
                let Some(sel) = self.selection.borrow().clone() else { return false };
                let k = usize::from(vkey != 36);
                let cur = (self.orientation.get().cast_signed() as isize).cast_unsigned();
                self.orientation.set(LABEL_NEXT_ORIENTATION[cur][k]);
                let pos = self.selection_position(&*sel);
                self.update_text_decal(pos, Some(&sel));
            }
            return false;
        }
        let Some(sel) = self.selection.borrow().clone() else { return false };
        if self.drag_state.get() != 0 {
            return false;
        }
        self.selection.borrow_mut().take();
        let pm = ctx().prop_manager();
        pm.remove_prop_a(sel.as_occupant().as_ref());
        drop(sel);
        true
    }

    /// Without a renderer, returns true. If the terrain pick fails, returns false.
    /// If the click hits an existing label, it is selected, its drag offset is recorded, the sound plays and the state becomes 1.
    /// Otherwise a new text decal enters the city. If the label dialog is cancelled, it is removed and false is returned.
    /// Otherwise the orientation is set to 1 when the rotation value is 0 or 2, else 0; the decal is updated, the label selected and true returned.
    pub fn on_mouse_down_l(&self, x: i32, y: i32, _k: u32) -> bool {
        let Some(r) = renderer() else { return true };
        let mut v = [0.0f32; 3];
        if !r.pick_terrain_screen(x, y, &mut v, false, true) {
            return false;
        }
        let pos = Vector3 { x: v[0], y: v[1], z: v[2] };
        if let Some(d) = self.get_decal_occupant_at(&pos) {
            self.drag_state.set(1);
            self.set_selection(Some(&d));
            let sel = self.selection.borrow().clone().expect("+0x50");
            let at = self.selection_position(&*sel);
            let ox = at.x - pos.x;
            let oy = at.y - pos.y;
            let oz = at.z - pos.z;
            self.drag_offset_xy.set(u64::from(ox.to_bits()) | u64::from(oy.to_bits()) << 32);
            self.drag_offset_z.set(oz.to_bits());
            if let Some(ss) = ctx().try_ss() {
                play_label_sound(&*ss, LABEL_SOUND.1);
            }
            drop(d);
            return true;
        }
        let d = new_text_decal_occupant();
        let pm = ctx().prop_manager();
        pm.add_city_prop_occupant(d.as_occupant().as_ref());
        if self.do_edit_label_ui(Some(&d)) {
            let dc = r.get_draw_context().expect("GetDrawContext (the original does not test)");
            self.orientation.set(u32::from((draw_context_f18(&dc) | 2) == 2));
            self.update_text_decal(pos, Some(&d));
            self.set_selection(Some(&d));
        } else {
            let pm = ctx().prop_manager();
            pm.remove_prop_a(d.as_occupant().as_ref());
        }
        drop(d);
        true
    }

    /// In the placing state (1), if the label dialog is cancelled, the label is deselected and removed; this does not check the selection for null.
    /// In the drag state (2), dynamic mode is turned off and the release sound plays.
    /// The state becomes 0 and returns true.
    pub fn on_mouse_up_l(&self, _x: i32, _y: i32, _k: u32) -> bool {
        match self.drag_state.get() {
            1 => {
                let sel = self.selection.borrow().clone();
                if !self.do_edit_label_ui(sel.as_ref()) {
                    self.set_selection(None);
                    let sel = sel.expect("+0x50 (the original does not test)");
                    let pm = ctx().prop_manager();
                    pm.remove_prop_a(sel.as_occupant().as_ref());
                }
            }
            2 => {
                if let Some(sel) = self.selection.borrow().clone() {
                    sel.set_dynamic(false);
                }
                if let Some(ss) = ctx().try_ss() {
                    play_label_sound(&*ss, LABEL_SOUND.2);
                }
            }
            _ => {}
        }
        self.drag_state.set(0);
        true
    }

    /// In state 1 with a selection, the state becomes 2 and dynamic mode is turned on.
    /// In state 2, if the terrain is hit under the mouse, the label is moved there.
    /// In state 0 with a renderer, the selection becomes the label under the mouse, or none. Returns true.
    pub fn on_mouse_move(&self, x: i32, y: i32, _k: u32) -> bool {
        if self.drag_state.get() == 1
            && let Some(sel) = self.selection.borrow().clone()
        {
            self.drag_state.set(2);
            sel.set_dynamic(true);
        }
        if self.drag_state.get() == 2
            && let Some(r) = renderer()
        {
            let mut v = [0.0f32; 3];
            if r.pick_terrain_screen(x, y, &mut v, false, true) {
                let sel = self.selection.borrow().clone();
                self.update_text_decal(Vector3 { x: v[0], y: v[1], z: v[2] }, sel.as_ref());
            }
        }
        if self.drag_state.get() != 0 {
            return true;
        }
        let Some(r) = renderer() else { return true };
        let mut v = [0.0f32; 3];
        let d = if r.pick_terrain_screen(x, y, &mut v, false, true) {
            self.get_decal_occupant_at(&Vector3 { x: v[0], y: v[1], z: v[2] })
        } else {
            None
        };
        self.set_selection(d.as_ref());
        drop(d);
        true
    }
}

impl Object for ViewInputControlLabelTool {
    // The interface lookup and AddRef forward to the base.
    crate::com_macros::view_input_control_faces!(ViewInputControlLabelTool);
    // AddRef / Release / RefCount: the count is behaviour (its last Release acts)
    fn count_op(&self, op: framework::refcount::Op) -> u32 {
        match op {
            framework::refcount::Op::AddRef => self.base.add_ref(),
            // Release forwards to the base.
            framework::refcount::Op::Release => {
                self.base.release_with(|| self.base.final_release_with(|| self.base.shutdown()))
            }
            framework::refcount::Op::Get => self.base.ref_count.get(),
        }
    }
}

#[cfg(test)]
mod tests_center_and_orientation;

// P-tools: the tool built as a COM object.
impl ViewInputControlLabelTool {
    /// Creates the tool inside an Rc that holds a reference to itself.
    pub fn new_rc() -> Rc<Self> {
        let rc = Rc::new(Self::new());
        *rc.me.borrow_mut() = Rc::downgrade(&rc);
        rc
    }
}

// ---- P-tools: the tool as a COM object (ViewInputControlInterface vtable) ----

/// ViewInputControlInterface of `ViewInputControlLabelTool`: the class's own overrides, the rest from ViewInputControl.
impl ::av_iface::ViewInputControlInterface for ViewInputControlLabelTool {
    fn init(&self) -> bool {
        ViewInputControlLabelTool::init(self)
    }
    fn shutdown(&self) -> bool {
        ViewInputControlLabelTool::shutdown(self)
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
    fn set_cursor_by_id(&self, cursor_by_id: u32) {
        ::av_iface::ViewInputControlInterface::set_cursor_by_id(&self.base, cursor_by_id);
    }
    fn set_window(&self, win: Option<&::std::rc::Rc<dyn ::av_iface::WinInterface>>) {
        ::av_iface::ViewInputControlInterface::set_window(&self.base, win);
    }
    fn is_self_scrolling_view(&self) -> bool {
        ::av_iface::ViewInputControlInterface::is_self_scrolling_view(&self.base)
    }
    fn should_stack(&self) -> bool {
        ::av_iface::ViewInputControlInterface::should_stack(&self.base)
    }
    fn on_character(&self, ch: i8) -> bool {
        ::av_iface::ViewInputControlInterface::on_character(&self.base, ch)
    }
    fn on_key_down(&self, vkey: u32, modifiers: u32) -> bool {
        ViewInputControlLabelTool::on_key_down(self, vkey, modifiers)
    }
    fn on_key_up(&self, key_code: u32, modifiers: u32) -> bool {
        ::av_iface::ViewInputControlInterface::on_key_up(&self.base, key_code, modifiers)
    }
    fn on_mouse_down_l(&self, x: i32, y: i32, modifiers: u32) -> bool {
        ViewInputControlLabelTool::on_mouse_down_l(self, x, y, modifiers)
    }
    fn on_mouse_down_r(&self, x: i32, y: i32, modifiers: u32) -> bool {
        ::av_iface::ViewInputControlInterface::on_mouse_down_r(&self.base, x, y, modifiers)
    }
    fn on_mouse_up_l(&self, x: i32, y: i32, modifiers: u32) -> bool {
        ViewInputControlLabelTool::on_mouse_up_l(self, x, y, modifiers)
    }
    fn on_mouse_up_r(&self, x: i32, y: i32, modifiers: u32) -> bool {
        ::av_iface::ViewInputControlInterface::on_mouse_up_r(&self.base, x, y, modifiers)
    }
    fn on_mouse_move(&self, x: i32, y: i32, modifiers: u32) -> bool {
        ViewInputControlLabelTool::on_mouse_move(self, x, y, modifiers)
    }
    fn on_mouse_wheel(&self, x: i32, y: i32, modifiers: u32, wheel_delta: i32) -> bool {
        ::av_iface::ViewInputControlInterface::on_mouse_wheel(&self.base, x, y, modifiers, wheel_delta)
    }
    fn on_mouse_exit(&self) -> bool {
        ::av_iface::ViewInputControlInterface::on_mouse_exit(&self.base)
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
