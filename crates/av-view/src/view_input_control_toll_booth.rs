//! The toll booth tool: follows the mouse, finds the straight network piece under the cursor and shows the footprint effect (`building_footprint_ok`/`_notok`) and a preview prop of the building.
//! `SL::spView3D` is not in `av_iface::sl`, so `on_mouse_move` reads the 3D view from the base control, which its init fills with that same global (`AddRef`).
//! `LotConfigurationObject` is `dyn Any` in av_iface: the fields read in [`primary_object_fields`] are obtained by downcasting to `av_networks::lot_configuration::LotConfigurationObject`.

use av_iface::prelude::ctx;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use ::av_lib::property::PropertyHelp;
use ::av_lib::view_input_control::ViewInputControl;
use av_iface::*;
use framework::cast::*;

/// Init stores the packed 64-bit constant 0x88e70b768bfc65a7: the low 32 bits are the tool ID and the high 32 bits are the cursor ID.
pub const TOLL_BOOTH_ID: u32 = 0x8bfc65a7;
pub const TOLL_BOOTH_CURSOR_ID: u32 = 0x88e70b76;

/// Half-cell offsets used to shift the cell center: -8.0 or 8.0. The index is whether bit 2 of the edge is clear (1 when clear, 0 when set).
const HALF_CELL_SHIFT: [f32; 2] = [-8.0, 8.0];

/// Lot configuration for each network type, indexed by network type (0..12).
pub const LOT_CONFIG_FOR_NETWORK_TYPE: [u32; 13] =
    [0xebf9a440, 0, 0x8bf9b356, 0x2bf9b3a8, 0, 0, 0xabf9a45c, 0, 0, 0, 0x4bf9b3e1, 0, 0x2bf9b222];

/// Network types tested by `pick_lot_and_state`, in that order.
const PICK_TYPES: [u32; 6] = [0, 2, 3, 6, 10, 12];

/// Cursor state of the toll tool, stored as an int on the struct.
pub const TOLL_CURSOR_INVALID: i32 = 0;
pub const TOLL_CURSOR_PLAIN: i32 = 1;
pub const TOLL_CURSOR_SHIFTED: i32 = 2;

/// Property values set on the preview prop.
const P_PREVIEW_A: u32 = 0x029244db;
const P_PREVIEW_B: u32 = 0x29f013e6;

const T0: VisualEffectTransitionType = VisualEffectTransitionType(0);

/// `on_mouse_move` reads these fields: the first entry of `ids`, x, y (copied as 32 bits) and z. The concrete type is `av_networks::lot_configuration::LotConfigurationObject`.
/// This panics if `ids` is empty.
fn primary_object_fields(obj: &Rc<LotConfigObject>) -> (u32, f32, f32, f32) {
    let o = &**obj;
    (o.ids[0], o.x, o.y, o.z)
}

/// ViewInputControlTollBooth (sizeof 0x58).
pub struct ViewInputControlTollBooth {
    /// Base input control state (the shared fields of `ViewInputControl`).
    pub base: ViewInputControl,
    /// The preview building's prop occupant.
    pub prop: RefCell<Option<Rc<dyn PropOccupantInterface>>>,
    /// The visual effect of the footprint.
    pub effect: RefCell<Option<Rc<dyn VisualEffectInterface>>>,
    /// The toll cursor state. The constructor does not set it: it stays 0 until Init sets it to 1.
    pub cursor_state: Cell<i32>,
    /// ID of the lot configuration of the current prop.
    pub lot_config_id: Cell<u32>,
}

impl Default for ViewInputControlTollBooth {
    fn default() -> Self {
        Self::new()
    }
}

impl ViewInputControlTollBooth {
    /// Builds the tool with the base initialized, a zeroed trailing field, and the prop and effect handles zeroed.
    pub fn new() -> Self {
        Self {
            base: ViewInputControl::new(),
            prop: RefCell::new(None),
            effect: RefCell::new(None),
            cursor_state: Cell::new(0),
            lot_config_id: Cell::new(0),
        }
    }

    /// Drop releases the effect and then the prop, without calling shutdown. The base's teardown releases nothing.
    pub fn drop_d2(&self) {
        let e = self.effect.borrow_mut().take();
        drop(e);
        let p = self.prop.borrow_mut().take();
        drop(p);
    }

    /// Returns true if already initialized. Otherwise stores the tool and cursor IDs, calls the base's init, and sets the cursor state field to 1.
    pub fn init(&self) -> bool {
        if self.base.initialized.get() {
            return true;
        }
        self.base.id.set(TOLL_BOOTH_ID);
        self.base.cursor_id.set(TOLL_BOOTH_CURSOR_ID);
        self.base.init();
        self.cursor_state.set(TOLL_CURSOR_PLAIN);
        true
    }

    /// Returns true if not initialized. If there is an effect, it is stopped, released and its handle cleared. The prop is kept; only drop releases it. Then the base's shutdown runs.
    pub fn shutdown(&self) -> bool {
        if !self.base.initialized.get() {
            return true;
        }
        let e = self.effect.borrow().clone();
        if let Some(e) = e {
            e.stop(T0);
            let old = self.effect.borrow_mut().take();
            drop(e);
            drop(old);
        }
        self.base.shutdown();
        true
    }

    /// Does not use `self`; `on_mouse_move` passes an arbitrary value.
    /// Zeroes the three outputs and sets `pos.x`/`pos.z` to the cell center, then looks up the network occupant at that cell (the true flag passed).
    /// The first type in [`PICK_TYPES`] present must be the only bit set in `GetNetworkFlag() & 0x1f4f`.
    /// Of the 4 edges (one byte each), none may have `&3` equal to 1 or 3, and exactly two must have 2, and they must be opposite. Edges 0 and 2 give `dir` 2; edges 1 and 3 give `dir` 1.
    /// Types 0, 3, 10 (0x409): state 1. Types 2, 6, 12 (0x1044): state 2, and the center moves half a cell (±8) along the piece's axis, toward the side of bit 2 of edge 1 (dir 2, in z) or edge 0 (dir 1, in x).
    pub fn pick_lot_and_state(&self, x: i32, z: i32, state: &mut i32, lot: &mut u32, dir: &mut u32, pos: &mut Vector3) {
        *state = 0;
        *lot = 0;
        *dir = 0;
        let city = ctx().city();
        city.cell_center_to_position(x, z, &mut pos.x, &mut pos.z);
        let map = ctx().traffic_network_map();
        let Some(occ) = map.find_network_occupant_of_type(x, z, 0x144d, true) else { return };
        let Some(ty) = PICK_TYPES.into_iter().find(|&t| occ.is_of_type(NetworkManager_eNetworkType(t))) else {
            return;
        };
        let flags = occ.get_network_flag() & 0x1f4f;
        if flags != (1u32 << ty) & flags {
            return;
        }
        let mut edges = occ.get_edge_types_flag(NetworkManager_eNetworkType(ty)).cast_unsigned();
        let mut is2 = [false; 4];
        let mut bit2 = [false; 4];
        let mut count = 0;
        for i in 0..4 {
            let b = edges.trunc::<u8>();
            let k = b & 3;
            if k | 2 == 3 {
                return;
            }
            is2[i] = k == 2;
            count += u32::from(is2[i]);
            bit2[i] = (b >> 2) & 1 != 0;
            edges >>= 8;
        }
        if count != 2 || (ty & 0xf) > 12 {
            return;
        }
        let t = ty & 0xf;
        if (0x409u64 >> t) & 1 != 0 {
            if is2[0] && is2[2] {
                *state = TOLL_CURSOR_PLAIN;
                *dir = 2;
            } else if is2[1] && is2[3] {
                *state = TOLL_CURSOR_PLAIN;
                *dir = 1;
            } else {
                return;
            }
        } else {
            if (0x1044u64 >> t) & 1 == 0 {
                return;
            }
            if is2[0] && is2[2] {
                *state = TOLL_CURSOR_SHIFTED;
                *dir = 2;
                pos.z += HALF_CELL_SHIFT[usize::from(!bit2[1])];
            } else if is2[1] && is2[3] {
                *state = TOLL_CURSOR_SHIFTED;
                *dir = 1;
                pos.x += HALF_CELL_SHIFT[usize::from(!bit2[0])];
            } else {
                return;
            }
        }
        *lot = LOT_CONFIG_FOR_NETWORK_TYPE[ty as usize];
    }

    /// Picks the terrain under the pointer, finds the cell under it (`PositionToCell`) and its center (`CellCenterToPosition`), then calls `pick_lot_and_state` and reads the terrain altitude at the center.
    /// The effect is stopped and released, then recreated as `building_footprint_notok` (state 0) or `building_footprint_ok` (states 1 and 2).
    /// The effect is placed at the center: if stopped, it is started. Its source transform is read, reset to identity, given the center as translation, flagged 1, and its counter incremented before being written back.
    /// On a new lot the old prop is removed. If the ID is non-zero, a prop for the configuration's building is created with flag 16 set, two bool properties, and its position set to the object's position minus 8 times its size.
    /// Finally the prop is moved to the center, facing `dir`.
    pub fn on_mouse_move(&self, x: i32, y: i32, _flags: u32) -> bool {
        let mut pick = [0.0f32; 3];
        let view = self.base.view3d.borrow().clone().expect("SL::spView3D");
        if !view.pick_terrain(x, y, &mut pick, false) {
            return true;
        }
        let city = ctx().city();
        // -0x74/-0x70: no initial value in the original; PositionToCell always writes them.
        let (mut cx, mut cz) = (0i32, 0i32);
        city.position_to_cell(pick[0], pick[2], &mut cx, &mut cz);
        let [px, _, pz] = &mut pick;
        city.cell_center_to_position(cx, cz, px, pz);
        let mut pos = Vector3 { x: 0.0, y: 0.0, z: 0.0 };
        let (mut state, mut lot, mut dir) = (0i32, 0u32, 0u32);
        self.pick_lot_and_state(cx, cz, &mut state, &mut lot, &mut dir, &mut pos);
        let terrain = ctx().terrain();
        pos.y = terrain.get_altitude(pos.x, pos.z);

        if self.cursor_state.get() != state {
            let e = self.effect.borrow().clone();
            if let Some(e) = e {
                if e.is_started() {
                    e.stop(T0);
                }
                let old = self.effect.borrow_mut().take();
                drop(e);
                drop(old);
            }
            self.cursor_state.set(state);
            let name = match state {
                TOLL_CURSOR_INVALID => Some("building_footprint_notok"),
                TOLL_CURSOR_PLAIN | TOLL_CURSOR_SHIFTED => Some("building_footprint_ok"),
                _ => None,
            };
            if let Some(name) = name {
                let em = ctx().effects_manager();
                let old = self.effect.borrow_mut().take();
                drop(old);
                let mut out = None;
                em.create_visual_effect_by_name(name, &mut out);
                *self.effect.borrow_mut() = out;
            }
        }

        let e = self.effect.borrow().clone();
        if let Some(e) = e {
            if !e.is_started() {
                e.start(T0);
            }
            let v = |x, y, z| Vector3 { x, y, z };
            let mut t = Transform {
                generation: 0,
                flags: 0,
                rot: Matrix3 { rows: [v(1.0, 0.0, 0.0), v(0.0, 1.0, 0.0), v(0.0, 0.0, 1.0)] },
                trans_scale: [0.0, 0.0, 0.0, 1.0],
            };
            e.get_source_transform(&mut t);
            t.trans_scale[0] = pos.x;
            t.trans_scale[1] = pos.y;
            t.trans_scale[2] = pos.z;
            t.flags |= 1;
            t.generation = t.generation.wrapping_add(1);
            e.set_source_transform(&t);
        }

        if lot != self.lot_config_id.get() {
            self.lot_config_id.set(lot);
            let p = self.prop.borrow().clone();
            if let Some(p) = p {
                let pm = ctx().prop_manager();
                let occ = p.as_occupant();
                pm.remove_prop_a(occ.as_ref());
                let old = self.prop.borrow_mut().take();
                drop(p);
                drop(old);
            }
            let id = self.lot_config_id.get();
            if id != 0 {
                let lcm = ctx().lot_configuration_manager();
                if let Some(lc) = lcm.get_lot_configuration(id) {
                    let (mut w, mut h) = (0u32, 0u32);
                    lc.get_size(&mut w, &mut h);
                    let mut key = PersistResourceKey { type_id: 0, group_id: 0, instance_id: 0 };
                    let obj = lc.get_primary_building_configuration_object().expect("primary building object");
                    let (bld_type, ox, oy, oz) = primary_object_fields(&obj);
                    // Converts `(w << 3) & 0x7ffffff8` to a float and subtracts from it.
                    let fx = ((w << 3) & 0x7fff_fff8).cast_signed().to_f32_lossy();
                    let fz = ((h << 3) & 0x7fff_fff8).cast_signed().to_f32_lossy();
                    let offset = [ox - fx, oy, oz - fz];
                    let bds = ctx().building_development_sim();
                    if bds.get_building_key_from_type(bld_type, &mut key) {
                        let pm = ctx().prop_manager();
                        let old = self.prop.borrow_mut().take();
                        drop(old);
                        let mut out = None;
                        let ok = pm.create_generic_prop(&mut key, &mut out);
                        *self.prop.borrow_mut() = out;
                        if ok {
                            let p = self.prop.borrow().clone().expect("CreateGenericProp: prop");
                            let occ = p.as_occupant().expect("AsOccupant");
                            occ.set_flag(16);
                            let h = occ.as_property_holder().expect("AsPropertyHolder");
                            PropertyHelp::set_property_value_bool(&*h, P_PREVIEW_A, true);
                            let h = occ.as_property_holder().expect("AsPropertyHolder");
                            PropertyHelp::set_property_value_bool(&*h, P_PREVIEW_B, true);
                            occ.set_position(&offset);
                        }
                    }
                }
            }
        }

        let p = self.prop.borrow().clone();
        if let Some(p) = p {
            let occ = p.as_occupant().expect("AsOccupant");
            occ.set_position(&[pos.x, pos.y, pos.z]);
            p.set_orientation(dir.cast_signed());
        }
        true
    }
}

impl Object for ViewInputControlTollBooth {
    crate::com_macros::view_input_control_faces!(ViewInputControlTollBooth);
    // AddRef / Release / RefCount: the count is behaviour (its last Release acts)
    fn count_op(&self, op: framework::refcount::Op) -> u32 {
        match op {
            framework::refcount::Op::AddRef => self.base.add_ref(),
            framework::refcount::Op::Release => {
                self.base.release_with(|| self.base.final_release_with(|| self.shutdown()))
            }
            framework::refcount::Op::Get => self.base.ref_count.get(),
        }
    }
}
crate::com_macros::view_input_control_into_rc!(ViewInputControlTollBooth);

impl ViewInputControlInterface for ViewInputControlTollBooth {
    fn init(&self) -> bool {
        ViewInputControlTollBooth::init(self)
    }
    fn shutdown(&self) -> bool {
        ViewInputControlTollBooth::shutdown(self)
    }
    fn get_id(&self) -> u32 {
        ViewInputControlInterface::get_id(&self.base)
    }
    fn set_id(&self, id: u32) {
        ViewInputControlInterface::set_id(&self.base, id);
    }
    fn get_cursor(&self) -> Option<Rc<dyn CursorInterface>> {
        ViewInputControlInterface::get_cursor(&self.base)
    }
    fn set_cursor(&self, cursor: Option<&Rc<dyn CursorInterface>>) {
        ViewInputControlInterface::set_cursor(&self.base, cursor);
    }
    fn set_cursor_by_id(&self, cursor_id: u32) {
        ViewInputControlInterface::set_cursor_by_id(&self.base, cursor_id);
    }
    fn set_window(&self, window: Option<&Rc<dyn WinInterface>>) {
        ViewInputControlInterface::set_window(&self.base, window);
    }
    fn is_self_scrolling_view(&self) -> bool {
        ViewInputControlInterface::is_self_scrolling_view(&self.base)
    }
    fn should_stack(&self) -> bool {
        ViewInputControlInterface::should_stack(&self.base)
    }
    fn on_character(&self, character: i8) -> bool {
        ViewInputControlInterface::on_character(&self.base, character)
    }
    fn on_key_down(&self, vkey: u32, modifiers: u32) -> bool {
        ViewInputControlInterface::on_key_down(&self.base, vkey, modifiers)
    }
    fn on_key_up(&self, vkey: u32, modifiers: u32) -> bool {
        ViewInputControlInterface::on_key_up(&self.base, vkey, modifiers)
    }
    fn on_mouse_down_l(&self, x: i32, y: i32, modifiers: u32) -> bool {
        ViewInputControlInterface::on_mouse_down_l(&self.base, x, y, modifiers)
    }
    fn on_mouse_down_r(&self, x: i32, y: i32, modifiers: u32) -> bool {
        ViewInputControlInterface::on_mouse_down_r(&self.base, x, y, modifiers)
    }
    fn on_mouse_up_l(&self, x: i32, y: i32, modifiers: u32) -> bool {
        ViewInputControlInterface::on_mouse_up_l(&self.base, x, y, modifiers)
    }
    fn on_mouse_up_r(&self, x: i32, y: i32, modifiers: u32) -> bool {
        ViewInputControlInterface::on_mouse_up_r(&self.base, x, y, modifiers)
    }
    fn on_mouse_move(&self, x: i32, y: i32, modifiers: u32) -> bool {
        ViewInputControlTollBooth::on_mouse_move(self, x, y, modifiers)
    }
    fn on_mouse_wheel(&self, x: i32, y: i32, modifiers: u32, wheel_delta: i32) -> bool {
        ViewInputControlInterface::on_mouse_wheel(&self.base, x, y, modifiers, wheel_delta)
    }
    fn on_mouse_exit(&self) -> bool {
        ViewInputControlInterface::on_mouse_exit(&self.base)
    }
    fn activate(&self) {
        ViewInputControlInterface::activate(&self.base);
    }
    fn deactivate(&self) {
        ViewInputControlInterface::deactivate(&self.base);
    }
    fn am_capturing(&self) -> bool {
        ViewInputControlInterface::am_capturing(&self.base)
    }
}
