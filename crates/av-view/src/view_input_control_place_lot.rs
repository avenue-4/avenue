//! The by-building-type and monopoly lot-configuration filters are pending: their inclusion checks depend on the fields of the lot-configuration filter, which is handled separately.
//! The place-lot occupant filter is an occupant filter; its base and macro are defined in `view_input_control_query.rs`.

use av_api::prelude::RoleLookup;
use av_iface::msg::{self, MessageId};
use av_iface::prelude::ctx;
#[cfg(test)]
use framework::message2::MessageServer2;
use std::rc::Rc;

use av_iface::*;

use crate::view_input_control_query::{OCCUPANT_TYPE_FLORA, OccupantFilter, occ_ref};

/// Occupant type that lot placement does not pick (besides flora).
pub const OCCUPANT_TYPE_0990B2EA: u32 = 0x0990b2ea;

/// PlaceLotOccupantFilter (sizeof 0x18).
#[derive(Default)]
pub struct PlaceLotOccupantFilter {
    pub base: OccupantFilter,
}
::av_lib::occupant_filter_com!(PlaceLotOccupantFilter, base, into_rc);

// Nothing to clean up on drop.

impl OccupantFilterInterface for PlaceLotOccupantFilter {
    /// Includes an occupant when its type, from `GetType`, passes `is_occupant_type_included`.
    fn is_occupant_included(&self, occupant: Option<&Rc<dyn OccupantInterface>>) -> bool {
        self.is_occupant_type_included(occ_ref(occupant).get_type())
    }
    /// Accepts every occupant type except `0x0990b2ea` and flora.
    fn is_occupant_type_included(&self, occupant_type: u32) -> bool {
        occupant_type != OCCUPANT_TYPE_0990B2EA && occupant_type != OCCUPANT_TYPE_FLORA
    }
    /// Accepts every property holder (always true).
    fn is_property_holder_included(&self, _a0: Option<&Rc<dyn PropertyHolderInterface>>) -> bool {
        true
    }
}

// ------------------------------------------------------------------ cSC4ViewInputControlPlaceLot (R8-O0-05)

use std::cell::{Cell, RefCell};

use ::av_lib::view_input_control::{LocalGridHelper, ViewInputControl};
use av_iface::sl;
use framework::libcxx::UnorderedSet;
use framework::message2::{MessageServer2Interface, TargetRef};

/// IID of the message-target-2 interface; querying for it returns the embedded message-target subobject.
pub const IID_PLACE_LOT_MESSAGE_TARGET2: u32 = 0x452294aa;

/// Neighbour step offsets (x and z deltas) used by `seek_compatible_networks`, four entries each.
const SEEK_KDX: [i32; 4] = [-1, 0, 1, 0];
const SEEK_KDZ: [i32; 4] = [0, -1, 0, 1];

/// Network type that `FindNetworkOccupant` looks for in `SeekCompatibleNetworks` (`mov $0x1045`).
const SEEK_NETWORK_MASK: u32 = 0x1045;

/// The network mask and the low-priority flags `get_lot_facing_street_count` uses: the `lot_facing_networks` rule
/// (the original's by default).
pub fn facing_street_masks() -> (u32, u32) {
    framework::extension::rules::with_current(|rules| {
        (rules.lot_facing_networks.mask, rules.lot_facing_networks.low_priority)
    })
}

use framework::x86::cvttss2si;

/// Preview prop entry (24 bytes); the preview list is stepped in 24-byte strides when lot configuration effects are released.
pub struct PreviewProp {
    /// Relative rotation, added to the shared rotation when draw attributes are set; only the low byte is used.
    pub relative_rotation: u8,
    /// X offset of the piece, as a float.
    pub offset_x: f32,
    pub offset_y_bits: i32,
    /// z offset of the piece (float, same).
    pub offset_z: f32,
    /// Prop occupant handle (`PropOccupantInterface`), held with a reference:
    /// `ReleaseLotConfigurationEffects` does the Release.
    pub prop: Rc<dyn PropOccupantInterface>,
}

/// The four values for each colour (blue, red) carried from one object to the next. With rotation at most 3 they are rewritten; with rotation above 3 the leftover values are reused.
/// They start at zero before the first object, so only rotation above 3 reads the initial value. The game uses only 0..3, so this never happens in practice.
#[derive(Default, Clone, Copy)]
struct ConstraintCarry {
    a: i32,
    b: i32,
    c: i32,
    d: i32,
}

/// Plain-data members of [`ViewInputControlPlaceLot`]; `Send + Sync`.
#[derive(Debug, Clone)]
pub struct PlaceLotState {
    /// The constructor's a2.
    pub building_mode: i32,
    pub current_facing: i32,
    pub last_facing: i32,
    pub mouse_z: i32,
    /// Argument a5.
    pub monopoly_flag: bool,
    pub placed_rect_x1: u32,
    pub placed_rect_z1: i32,
    pub placed_rect_x2: i32,
    pub placed_rect_z2: i32,
    /// A 3D vector (`Vector3`); y starts as 0xff7fffff, -`FLT_MAX`.
    pub last_position: Vector3,
    pub feedback_ok: u8,
    pub feedback_fits: u8,
    /// Side length of the outline texture, stored as a float.
    pub texture_side: f32,
    /// Base rotation of the model; only its low byte is read when draw attributes are set.
    pub base_rotation: i32,
    /// x offset of the model's center.
    pub model_offset_x: f32,
    pub model_offset_y_bits: u32,
    /// z offset of the model's center.
    pub model_offset_z: f32,
    pub coverage_effect_active: u8,
    pub coverage_radii: u64,
    pub coverage_categories: u32,
    /// (-100000, 8 B).
    pub building_cost: i64,
    /// (-100000, 8 B).
    pub lot_cost: i64,
    /// (242 makes `CanDemolishLot` ask for 0x800 instead of 0x2800).
    pub view_id: i32,
    pub toll_booth_mode: bool,
    /// (1000).
    pub placements_left: i32,
}

const _: fn() = || {
    fn ok<T: Send + Sync>() {}
    ok::<PlaceLotState>();
};

/// The place-lot input control (`ViewInputControlPlaceLot`). Its base control is in `base`,
/// and its message target is in `target`.
pub struct ViewInputControlPlaceLot {
    /// The base view input control.
    pub base: ViewInputControl,
    /// Lot configuration ID (a3; `GetLotCenterAndCellCoverage` asks `lot_config_manager` for it).
    pub lot_config_id: Cell<u32>,
    /// The kind of building (a4).
    pub building_type: Cell<u32>,
    /// Turn value, 0..3.
    pub rotation: Cell<u32>,
    pub mouse_x: Cell<u32>,
    /// Shared handle to the lot configuration manager (`LotConfigurationManagerInterface`); Init takes a
    /// reference to it.
    pub lot_config_manager: RefCell<Option<Rc<dyn LotConfigurationManagerInterface>>>,
    /// An unordered set of the candidate configurations, as unsigned ints (`max_load_factor` 1.0).
    pub lot_config_ids: RefCell<UnorderedSet<u32>>,
    /// Building development simulator handle (`BuildingDevelopmentSimulatorInterface`); Init fills it from
    /// the shared simulator pointer.
    pub building_dev_sim: RefCell<Option<Rc<dyn BuildingDevelopmentSimulatorInterface>>>,
    /// A list of the building types, as unsigned ints.
    pub building_types: RefCell<Vec<u32>>,
    /// A string.
    pub name_e0: RefCell<EngineString>,
    /// The local grid helper (`LocalGridHelper`).
    pub grid_helper: LocalGridHelper,
    /// A string.
    pub name_110: RefCell<EngineString>,
    /// A string.
    pub name_138: RefCell<EngineString>,
    /// A visual effect handle (`VisualEffectInterface`).
    pub effect_160: RefCell<Option<Rc<dyn VisualEffectInterface>>>,
    /// A visual effect handle (`VisualEffectInterface`).
    pub effect_168: RefCell<Option<Rc<dyn VisualEffectInterface>>>,
    /// A visual effect handle (`VisualEffectInterface`).
    pub effect_170: RefCell<Option<Rc<dyn VisualEffectInterface>>>,
    /// The prop occupant of the preview building (`PropOccupantInterface`).
    pub preview_prop: RefCell<Option<Rc<dyn PropOccupantInterface>>>,
    /// A list of visual effect handles (`VisualEffectInterface`).
    pub effects_180: RefCell<Vec<Option<Rc<dyn VisualEffectInterface>>>>,
    /// A list of visual effect handles (`VisualEffectInterface`).
    pub effects_198: RefCell<Vec<Option<Rc<dyn VisualEffectInterface>>>>,
    /// A texture binding handle (`TextureBindingRef`); releasing it drops the Rc.
    pub texture_binding: RefCell<Option<Rc<TextureBindingRef>>>,
    /// A list of `PreviewProp`.
    pub preview_props: RefCell<Vec<PreviewProp>>,
    /// The message target subobject (the owner writes it; Init and Shutdown pass it to the shared message
    /// service pointer).
    pub target: RefCell<Option<TargetRef>>,
    /// This exists only in Avenue: whether `init` left the lot's data view unpushed during a giant city replay
    /// ([`giant_replay_skip_ui`]), so `shutdown` leaves it unpopped.
    data_view_push_skipped: Cell<bool>,
    st: RefCell<PlaceLotState>,
}

plain_state_accessors!(ViewInputControlPlaceLot, st, {
    /// The constructor's a2.
    building_mode / put_building_mode: i32,
    current_facing / put_current_facing: i32,
    last_facing / put_last_facing: i32,
    mouse_z / put_mouse_z: i32,
    /// Argument a5.
    monopoly_flag / put_monopoly_flag: bool,
    placed_rect_x1 / put_placed_rect_x1: u32,
    placed_rect_z1 / put_placed_rect_z1: i32,
    placed_rect_x2 / put_placed_rect_x2: i32,
    placed_rect_z2 / put_placed_rect_z2: i32,
    /// A 3D vector (`Vector3`); y starts as 0xff7fffff, -`FLT_MAX`.
    last_position / put_last_position: Vector3,
    feedback_ok / put_feedback_ok: u8,
    feedback_fits / put_feedback_fits: u8,
    /// Side length of the outline texture, stored as a float.
    texture_side / put_texture_side: f32,
    /// Base rotation of the model; only its low byte is read when draw attributes are set.
    base_rotation / put_base_rotation: i32,
    /// x offset of the model's center.
    model_offset_x / put_model_offset_x: f32,
    model_offset_y_bits / put_model_offset_y_bits: u32,
    /// z offset of the model's center.
    model_offset_z / put_model_offset_z: f32,
    coverage_effect_active / put_coverage_effect_active: u8,
    coverage_radii / put_coverage_radii: u64,
    coverage_categories / put_coverage_categories: u32,
    /// (-100000, 8 B).
    building_cost / put_building_cost: i64,
    /// (-100000, 8 B).
    lot_cost / put_lot_cost: i64,
    /// (242 makes `CanDemolishLot` ask for 0x800 instead of 0x2800).
    view_id / put_view_id: i32,
    toll_booth_mode / put_toll_booth_mode: bool,
    /// (1000).
    placements_left / put_placements_left: i32,
});

impl ViewInputControlPlaceLot {
    /// Creates the view input control. The arguments are stored in their matching fields; the fields at -1 are set to -1, the float field to -`f32::MAX` (0xff7fffff), two cost fields to -100000, one field to 1000, and all other fields to zero.
    pub fn new(building_mode: i32, lot_config_id: u32, building_type: u32, monopoly: bool) -> Self {
        let ids = UnorderedSet::new();
        Self {
            st: RefCell::new(PlaceLotState {
                building_mode: building_mode,
                current_facing: 0,
                last_facing: -1,
                mouse_z: 0,
                monopoly_flag: monopoly,
                placed_rect_x1: 0,
                placed_rect_z1: 0,
                placed_rect_x2: -1,
                placed_rect_z2: -1,
                last_position: Vector3 { x: 0.0, y: f32::from_bits(0xff7f_ffff), z: 0.0 },
                feedback_ok: 0,
                feedback_fits: 0,
                texture_side: 0.0,
                base_rotation: 0,
                model_offset_x: 0.0,
                model_offset_y_bits: 0,
                model_offset_z: 0.0,
                coverage_effect_active: 0,
                coverage_radii: 0,
                coverage_categories: 0,
                building_cost: -100000,
                lot_cost: -100000,
                view_id: 0,
                toll_booth_mode: false,
                placements_left: 1000,
            }),
            base: ViewInputControl::new(),
            lot_config_id: Cell::new(lot_config_id),
            building_type: Cell::new(building_type),
            rotation: Cell::new(0),
            mouse_x: Cell::new(0),
            lot_config_manager: RefCell::new(None),
            lot_config_ids: RefCell::new(ids),
            building_dev_sim: RefCell::new(None),
            building_types: RefCell::new(Vec::new()),
            name_e0: RefCell::new(EngineString::new()),
            grid_helper: LocalGridHelper::new(),
            name_110: RefCell::new(EngineString::new()),
            name_138: RefCell::new(EngineString::new()),
            effect_160: RefCell::new(None),
            effect_168: RefCell::new(None),
            effect_170: RefCell::new(None),
            preview_prop: RefCell::new(None),
            effects_180: RefCell::new(Vec::new()),
            effects_198: RefCell::new(Vec::new()),
            texture_binding: RefCell::new(None),
            preview_props: RefCell::new(Vec::new()),
            target: RefCell::new(None),
            data_view_push_skipped: Cell::new(false),
        }
    }

    /// Whether this object answers the given interface ID: the message-target-2 IID and 1 (which yield the embedded message-target subobject), and 0xc6bb8345 (which yields this control, with a reference added). Any other ID is refused and the output is left untouched.
    pub fn accepts_iid(&self, iid: u32) -> bool {
        if iid != IID_PLACE_LOT_MESSAGE_TARGET2 && iid != framework::object::IID_OBJECT && iid != IID_VIEW_INPUT_CONTROL
        {
            return false;
        }
        self.add_ref();
        true
    }

    /// Increments the reference count and returns the new count.
    pub fn add_ref(&self) -> u32 {
        self.base.add_ref()
    }

    /// Decrements the reference count while it is at least 2 and returns the new count. Otherwise runs the final release (shutdown) and returns 0.
    /// The memory is owned by the caller's `Rc`, so only the shutdown runs here.
    pub fn release(&self) -> u32 {
        self.base.release_with(|| self.base.final_release_with(|| self.shutdown()))
    }

    /// Tears down the lot configuration's effects and props:
    /// - The effects are stopped if started, then released and cleared.
    /// - The outline texture is cleared and released.
    /// - Each non-null entry of the two effect lists is stopped in a first pass, front to back, then released back to front and the list emptied.
    /// - The preview prop, if its occupant is flagged, is removed from the prop manager; then it is released and cleared.
    /// - The preview props are removed and released one by one, leaving the list empty.
    pub fn release_lot_configuration_effects(&self) {
        let t0 = VisualEffectTransitionType(0);
        for slot in [&self.effect_160, &self.effect_168, &self.effect_170] {
            let e = slot.borrow().clone();
            if let Some(e) = e {
                if e.is_started() {
                    e.stop(t0);
                }
                let old = slot.borrow_mut().take();
                drop(e);
                drop(old);
            }
        }
        let tb = self.texture_binding.borrow_mut().take();
        drop(tb);
        for v in [&self.effects_180, &self.effects_198] {
            let n = v.borrow().len();
            for i in 0..n {
                let e = v.borrow().get(i).cloned().flatten();
                if let Some(e) = e {
                    e.stop(t0);
                }
            }
            loop {
                let last = v.borrow_mut().pop();
                match last {
                    Some(e) => drop(e),
                    None => break,
                }
            }
        }
        // The prop manager is fetched before the preview prop is checked.
        let pm = ctx().try_prop_manager();
        let prop = self.preview_prop.borrow().clone();
        if let Some(prop) = prop {
            Self::remove_city_prop(pm.as_ref(), &*prop);
            let old = self.preview_prop.borrow_mut().take();
            drop(prop);
            drop(old);
        }
        let props = std::mem::take(&mut *self.preview_props.borrow_mut());
        for p in props {
            Self::remove_city_prop(pm.as_ref(), &*p.prop);
            drop(p);
        }
    }

    /// The part of `ReleaseLotConfigurationEffects` that removes a prop from the city: `AsOccupant`, IsFlagSet(1)
    /// and, if set, RemoveProp(AsOccupant()).
    fn remove_city_prop(pm: Option<&Rc<dyn PropManagerInterface>>, prop: &dyn PropOccupantInterface) {
        let occ = prop.as_occupant().expect("cISC4PropOccupant::AsOccupant null");
        if occ.is_flag_set(1) {
            let o = prop.as_occupant();
            pm.expect("SL::spPropManager null").remove_prop_a(o.as_ref());
        }
    }

    /// Applies placement and draw attributes to the preview prop first, offset by its stored offset and rotated by the shared rotation plus its base rotation. Then each preview prop in the list is handled the same way, using its own offset and rotation (see [`place_one_prop`]).
    /// The occupant and prop managers are fetched once, at the start.
    pub fn set_prop_occupant_draw_attributes(&self, pos: &Vector3, attrs: &mut [u32; 5], place: bool) {
        let om = ctx().try_occupant_manager();
        let pm = ctx().try_prop_manager();
        let prop = self.preview_prop.borrow().clone().expect("+0x178 null");
        let base_rot = self.base_rotation().trunc::<u8>();
        let (dx, dz) = (self.model_offset_x(), self.model_offset_z());
        Self::place_one_prop(
            &*prop,
            self.rotation.get(),
            base_rot,
            dx,
            dz,
            pos,
            attrs,
            place,
            om.as_ref(),
            pm.as_ref(),
        );
        let n = self.preview_props.borrow().len();
        for i in 0..n {
            let (p, r, ox, oz) = {
                let v = self.preview_props.borrow();
                (v[i].prop.clone(), v[i].relative_rotation, v[i].offset_x, v[i].offset_z)
            };
            Self::place_one_prop(&*p, self.rotation.get(), r, ox, oz, pos, attrs, place, om.as_ref(), pm.as_ref());
        }
    }

    /// One placement step, applied to each piece. The position is `pos` shifted in x and z by the rotation `rot`: 0 gives (x-dx, z-dz); 1 gives (x+dz, z-dx); 2 gives (x+dx, z+dz); 3 gives (x-dz, z+dx); above 3 leaves `pos` unchanged.
    /// Without `place`: if the occupant is flagged, it is removed from the prop manager and nothing else happens.
    /// With `place`: the orientation is the signed `(rot + extra) % 4` and the position is set. If the occupant is flagged and the prop's orientation differs, the orientation is set, message 0x99ef1145 is posted, and the occupant is moved. Without the flag, the orientation is set and the prop is added to the city.
    /// Then each model of the placeable object receives properties 5 and the draw attributes.
    #[allow(clippy::too_many_arguments)]
    fn place_one_prop(
        prop: &dyn PropOccupantInterface,
        rot: u32,
        extra: u8,
        dx: f32,
        dz: f32,
        pos: &Vector3,
        attrs: &mut [u32; 5],
        place: bool,
        om: Option<&Rc<dyn OccupantManagerInterface>>,
        pm: Option<&Rc<dyn PropManagerInterface>>,
    ) {
        let occ = prop.as_occupant().expect("cISC4PropOccupant::AsOccupant null");
        let mut p = [pos.x, pos.y, pos.z];
        match rot {
            0 => {
                p[0] = pos.x - dx;
                p[2] = pos.z - dz;
            }
            1 => {
                p[0] = pos.x + dz;
                p[2] = pos.z - dx;
            }
            2 => {
                p[0] = pos.x + dx;
                p[2] = pos.z + dz;
            }
            3 => {
                p[0] = pos.x - dz;
                p[2] = pos.z + dx;
            }
            _ => {}
        }
        if !place {
            if occ.is_flag_set(1) {
                pm.expect("SL::spPropManager null").remove_prop_a(Some(&occ));
            }
            return;
        }
        let facing = (rot.wrapping_add(u32::from(extra)).cast_signed()) % 4;
        occ.set_position(&p);
        if occ.is_flag_set(1) {
            if facing.cast_unsigned() != prop.get_orientation() {
                prop.set_orientation(facing);
                occ.post_occupant_message(0x99ef_1145, 0);
            }
            om.expect("SL::spOccupantManager null").move_occupant(Some(&occ), true);
        } else {
            prop.set_orientation(facing);
            pm.expect("SL::spPropManager null").add_city_prop_occupant(Some(&occ));
        }
        let Some(po) = occ.get_placeable_object() else { return };
        let mut count = po.get_model_count().cast_unsigned();
        if count != 0 {
            // Allocates `count` empty model slots, all `None`.
            let mut models: Vec<Option<Rc<dyn ModelInstanceInterface>>> = vec![None; count as usize];
            po.get_models(&mut models, &mut count);
            let mut i = 0usize;
            loop {
                let m = models[i].clone().expect("cIS3DModelInstance null");
                m.set_properties(5);
                m.set_draw_attributes(attrs);
                i += 1;
                if count <= i.trunc::<u32>() {
                    break;
                }
            }
        }
    }

    /// Checks whether a lot can be demolished over the given rectangle. Builds a cell region covering every cell of the rectangle (bit rows of 32 cells, all set), then returns the demolition system's `DemolishRegion` result for it, with flag 0x800 for view 242 and 0x2800 otherwise, passing the cost through. The first three arguments are not used.
    pub fn can_demolish_lot(
        &self,
        _lot_config: Option<&Rc<dyn LotConfigurationInterface>>,
        _pos: &Vector3,
        _facing: i32,
        rect: &GridRect<i32>,
        cost: Option<&mut i64>,
    ) -> bool {
        let demolition = ctx().try_demolition();
        let w = (rect.x2 + 1).wrapping_sub(rect.x1).cast_unsigned();
        let h = (rect.y2 + 1).wrapping_sub(rect.y1).cast_unsigned();
        let words = (h >> 5) + u32::from(h & 31 != 0);
        let region = CellRegion::<i32> {
            bounds: *rect,
            unused_10: 0,
            width: w,
            height: h,
            row_word_count: words,
            rows: (0..w).map(|_| vec![u32::MAX; words as usize]).collect(),
        };
        let flags = if self.view_id() == 242 { 0x800 } else { 0x2800 };
        demolition.expect("SL::spDemolition null").demolish_region(
            false,
            &region,
            Demolition_PrivilegeType(1),
            flags,
            true,
            None,
            cost,
            None,
            None,
            0,
            0,
        )
    }

    /// Computes the lot's centre and covered cells from position `x`, `z`. Looks up the configuration (returns false without one) and its size; for facings 1 and 3 the width and depth are swapped. Per axis, with `w` the terrain's cell width:
    /// - even size: `c = (int)((0.5*w + x) / w)`, centre `c*w`, cells `c - n/2 ..= c + n/2 - 1`;
    /// - odd size: `c = (int)(x / w)`, centre `(c + 0.5)*w`, cells `c - n/2 ..= c + n/2`.
    ///   Writes the outputs and returns whether the rectangle lies within the terrain (x1 >= 0, x2 < `CellCountX`, y1 >= 0, y2 < `CellCountZ`).
    pub fn get_lot_center_and_cell_coverage(
        &self,
        facing: i32,
        x: f32,
        z: f32,
        out_x: &mut f32,
        out_z: &mut f32,
        rect: &mut GridRect<i32>,
    ) -> bool {
        let terrain = ctx().try_terrain();
        let mgr = self.lot_config_manager.borrow().clone().expect("+0x68 null");
        let Some(lc) = mgr.get_lot_configuration(self.lot_config_id.get()) else {
            return false;
        };
        let (mut sx, mut sz) = (0u32, 0u32);
        lc.get_size(&mut sx, &mut sz);
        if (facing | 2) == 3 {
            std::mem::swap(&mut sx, &mut sz);
        }
        let terrain = terrain.expect("SL::spTerrain null");
        let w = terrain.cell_width();
        let (sx, sz) = (sx.cast_signed(), sz.cast_signed());
        let (x1, x2);
        if sx & 1 == 0 {
            let c = cvttss2si((0.5f32 * w + x) / w);
            *out_x = c.to_f32_lossy() * w;
            let half = sx / 2;
            x2 = half.wrapping_add(c).wrapping_sub(1);
            x1 = c.wrapping_sub(half);
        } else {
            let c = cvttss2si(x / w);
            *out_x = (c.to_f32_lossy() + 0.5f32) * w;
            let half = sx / 2;
            x1 = c.wrapping_sub(half);
            x2 = half.wrapping_add(c);
        }
        rect.x1 = x1;
        rect.x2 = x2;
        let (y1, y2);
        if sz & 1 == 0 {
            let c = cvttss2si((0.5f32 * w + z) / w);
            *out_z = c.to_f32_lossy() * w;
            let half = sz / 2;
            y2 = half.wrapping_add(c).wrapping_sub(1);
            y1 = c.wrapping_sub(half);
        } else {
            let c = cvttss2si(z / w);
            *out_z = (c.to_f32_lossy() + 0.5f32) * w;
            let half = sz / 2;
            y1 = c.wrapping_sub(half);
            y2 = half.wrapping_add(c);
        }
        rect.y1 = y1;
        rect.y2 = y2;
        rect.x1 >= 0 && rect.x2 < terrain.cell_count_x() && rect.y1 >= 0 && rect.y2 < terrain.cell_count_z()
    }

    /// Counts street pieces in the row of cells just outside the lot: before its first row for facing 0, after its last column for 1, after its last row for 2, before its first column for 3. It checks as many cells as the lot's side length (swapped for facings 1 and 3).
    /// Each in-terrain cell holding a piece of network 0x449 (the city's traffic network occupant) adds 4 if flag 0x40 is set; otherwise 2 if flag 1 is set; otherwise 1 if any of flag 0x408 is set.
    /// Facings outside 0..3 return 0.
    pub fn get_lot_facing_street_count(
        &self,
        rect: &GridRect<i32>,
        lot_config: &dyn LotConfigurationInterface,
        _pos: &Vector3,
        facing: i32,
    ) -> i32 {
        let terrain = ctx().terrain();
        let city = ctx().city();
        let net = city.get_traffic_network();
        let count_x = terrain.cell_count_x();
        let count_z = terrain.cell_count_z();
        let (mut sx, mut sz) = (0u32, 0u32);
        lot_config.get_size(&mut sx, &mut sz);
        if (facing | 2) == 3 {
            std::mem::swap(&mut sx, &mut sz);
        }
        let (mut x, mut z, dx, dz, n) = match facing {
            0 => (rect.x1, rect.y1.wrapping_sub(1), 1, 0, sx),
            1 => (rect.x2.wrapping_add(1), rect.y1, 0, 1, sz),
            2 => (rect.x1, rect.y2.wrapping_add(1), 1, 0, sx),
            3 => (rect.x1.wrapping_sub(1), rect.y1, 0, 1, sz),
            _ => return 0,
        };
        let mut count: i32 = 0;
        if n == 0 {
            return 0;
        }
        let (mask, low_flags) = facing_street_masks();
        let mut left = n;
        loop {
            left = left.wrapping_sub(1);
            if z < count_z && x < count_x && (x | z) >= 0 {
                let occ = net
                    .as_ref()
                    .expect("cISC4City::GetTrafficNetwork null")
                    .find_network_occupant_of_type(x, z, mask, true);
                if let Some(occ) = occ {
                    let flag = occ.get_network_flag();
                    count = count.wrapping_add(if flag & 0x40 != 0 {
                        4
                    } else if flag & 1 != 0 {
                        2
                    } else {
                        i32::from(flag & low_flags != 0)
                    });
                }
            }
            x = x.wrapping_add(dx);
            z = z.wrapping_add(dz);
            if left == 0 {
                break;
            }
        }
        count
    }

    /// Checks whether the network-0x1045 cells of the rectangle can be connected without meeting a conflicting piece. For each such cell (x outer, z inner) a breadth-first search runs. A piece whose flags match the conflict mask `((1 << type) & 0x1fff) ^ 0x401fff` makes the result false. While depth is below `max_depth`, the active edges (bits 0..3) push neighbours at depth + 1 along the offsets. Returns true with no conflict.
    /// There is no visited set, so cells may be revisited.
    pub fn seek_compatible_networks(&self, rect: &GridRect<i32>, max_depth: i32, network_type: i32) -> bool {
        let shift = u32::from(network_type.trunc::<u8>()) & 31;
        let bad = ((1u32 << shift) & 0x1fff) ^ 0x401fff;
        let mut x = rect.x1;
        if x > rect.x2 {
            return true;
        }
        let net = || ctx().traffic_network_map();
        loop {
            let mut z = rect.y1;
            if z <= rect.y2 {
                loop {
                    if net().find_network_occupant_of_type(x, z, SEEK_NETWORK_MASK, true).is_some() {
                        let mut queue: std::collections::VecDeque<(i32, i32, i32)> = std::collections::VecDeque::new();
                        queue.push_back((x, z, 0));
                        while let Some((cx, cz, depth)) = queue.pop_front() {
                            if let Some(occ) = net().find_network_occupant_of_type(cx, cz, SEEK_NETWORK_MASK, true) {
                                if occ.has_any_network_flag(bad) {
                                    return false;
                                }
                                if depth < max_depth {
                                    let mut edges = occ.get_active_edges();
                                    for i in 0..4 {
                                        if edges & 1 != 0 {
                                            queue.push_back((
                                                SEEK_KDX[i].wrapping_add(cx),
                                                SEEK_KDZ[i].wrapping_add(cz),
                                                depth + 1,
                                            ));
                                        }
                                        edges >>= 1;
                                    }
                                }
                            }
                        }
                    }
                    let more = z < rect.y2;
                    z = z.wrapping_add(1);
                    if !more {
                        break;
                    }
                }
            }
            let more = x < rect.x2;
            x = x.wrapping_add(1);
            if !more {
                break;
            }
        }
        true
    }
}

// ------------------------------------------------------------------ R9-O0-11a / R9-O0-11b

/// ID of the control and of the cursor that Init writes.
pub const PLACE_LOT_ID: u32 = 0x88f1_54fb;
pub const PLACE_LOT_CURSOR_ID: u32 = 0x88e7_0b76;
/// The messages that Init registers with the shared message service (adding notifications) and
/// Shutdown removes (removing notifications), in that order.
pub const PLACE_LOT_MESSAGES: msg::Subscriptions = msg::subscriptions![
    msg::ZoneNotification,
    msg::OccupantInserted,
    msg::OccupantRemoved,
    msg::PlaceLotEffectDone,
    msg::ViewChanged,
    msg::EffectsParsed,
];
/// Lot configuration used for the toll booth. `init` enables the toll-booth flag when the requested lot is this one.
pub const TOLL_BOOTH_LOT_CONFIG: u32 = 0xebf9_a440;
/// Lot configuration per network type (16 entries): only types 0, 2, 6 and 12 have a lot. Element 2 is 0x8bf9b356 (B0260), the same lot as element 2 of the toll booth control's lot table.
pub const TOLL_BOOTH_LOT_CONFIG_FOR_NETWORK_TYPE: [u32; 16] =
    [0xebf9_a440, 0, 0x8bf9_b356, 0, 0, 0, 0xabf9_a45c, 0, 0, 0, 0, 0, 0x2bf9_c722, 0, 0, 0];
/// Cursor text that Shutdown clears (`ClearCursorText`, `mov $0xe9c877fa`).
const PLACE_LOT_CURSOR_TEXT: u32 = 0xe9c8_77fa;
/// Group of the `CanPlaceLot` messages (`cSLString(0xa419226, ...)`).
const CAN_PLACE_LOT_TEXT_GROUP: u32 = 0x0a41_9226;
/// Message instances for `CanPlaceLot`, indexed by the result of `CanCreatePloppedLot` (0..7).
const CAN_PLACE_LOT_TEXT: [u32; 8] =
    [0xca71_1914, 0xaa71_194e, 0xaa71_1938, 0x6a71_193f, 0xcabc_118f, 0x6a71_1955, 0xaa71_195c, 0x6a71_1944];
/// `CanPlaceLot` message when the result is 8 and `CanDemolishLot` fails.
const CAN_PLACE_LOT_TEXT_DEMOLISH: u32 = 0x6a71_1969;
/// Network type searched by `PickTollBoothLotAndOrientation` (`mov $0x1045`).
const TOLL_BOOTH_NETWORK_MASK: u32 = 0x1045;

/// `SL::spMS2` as MessageServer2Interface (the av_iface slot is `dyn Any`).
fn ms2() -> Option<Rc<dyn MessageServer2Interface>> {
    ctx().try_ms2()
}

/// Geometry and labels of the two debug pick dialogs.
pub struct TypePickDialog {
    /// Window ID set on the dialog's window.
    pub id: u32,
    /// The caption (inline EngineString bytes).
    pub caption: &'static str,
    /// `SetSize` of the WinGen (at 100, 100).
    pub size: (i32, i32),
    /// `SetSize` of the grid (at 4, 38).
    pub grid_size: (i32, i32),
    /// `SetColumnWidth` of column 1 (column 0 is 100).
    pub col1_width: i32,
}
/// `DoUserLotConfigurationTypePick`: ID 0x4a974bf3 (1251429363), "Lot Plop".
pub const TYPE_PICK_LOT: TypePickDialog =
    TypePickDialog { id: 0x4a97_4bf3, caption: "Lot Plop", size: (600, 300), grid_size: (592, 258), col1_width: 480 };
/// `DoUserBuildingTypePick`: ID 0x4a974b9b (1251429275), "Building Selection".
pub const TYPE_PICK_BUILDING: TypePickDialog = TypePickDialog {
    id: 0x4a97_4b9b,
    caption: "Building Selection",
    size: (350, 300),
    grid_size: (342, 258),
    col1_width: 230,
};

/// Shared body of the two debug pick dialogs. Builds a modal window (title, position (100, 100), size, fill colour, flags, private buffer) containing a listbox-style grid with two columns. Each id is added as a row: column 0 shows `0x%08x`, column 1 shows the name. The row for `current` is selected, the grid is sorted by the second column, and the window restores its saved location, runs modally, then saves its location.
/// If a row is selected, its hex id in column 0 is parsed and returned; otherwise `current` is returned. The windows are released and destroyed afterwards. With no selection, the row stays at the id count.
/// The dialog blocks until closed; it only opens from the place-lot debug cheats (an empty lot or building request).
pub fn type_pick_dialog(
    d: &TypePickDialog,
    current: u32,
    ids: &[u32],
    name: &mut dyn FnMut(u32, &mut EngineString),
) -> u32 {
    use av_win::controls::r#gen::{WinGen, WinGenInterface};
    use av_win::controls::grid::{WinGrid, WinGridInterface};
    use av_win::win::{WinInterface as _, WinRef};
    let wm = av_win::services::wm().expect("RZ::WM()");
    // The AddRef/Release pairs of both windows are their `Rc`s (av_win windows count by Rc).
    let g = WinGen::new();
    g.set_id(d.id);
    g.set_caption(d.caption);
    g.win_move_to(100, 100);
    g.set_size(d.size.0, d.size.1);
    g.set_fill_color_rgb3(128, 128, 255);
    WinGenInterface::set_win_gen_flag(&*g, 1, true);
    WinGenInterface::set_win_gen_flag(&*g, 2, false);
    WinGenInterface::set_win_gen_flag(&*g, 16, true);
    g.private_buffer(true);
    let grid = WinGrid::new();
    grid.win_move_to(4, 38);
    grid.set_size(d.grid_size.0, d.grid_size.1);
    grid.set_fill_color_rgb3(255, 255, 255);
    grid.act_like_a_listbox(2, 1, false);
    grid.set_column_width(0, 1, 100);
    grid.set_column_width(1, 1, d.col1_width);
    let mut row = 0i32;
    let mut text = EngineString::new();
    for &id in ids {
        text = EngineString::from_str(&format!("0x{id:08x}"));
        grid.set_cell_text_value(0, 0x7fff_ffff, Some(text.as_str().as_bytes()), u32::MAX, 1, false);
        name(id, &mut text);
        grid.set_cell_text_value(1, 0x7fff_ffff, Some(text.as_str().as_bytes()), u32::MAX, 1, false);
        if id == current {
            grid.set_selection(0, row);
        }
        row += 1;
    }
    grid.sort_column(1, 0, true, None);
    if let Some(c) = grid.get_selection() {
        row = c.row;
    }
    grid.scroll_to_row(row);
    let gw: WinRef = g.clone();
    let gridw: WinRef = grid.clone();
    gw.child_add(&gridw);
    let saver = ctx().win_location_saver();
    saver.restore_window_location(Some(&gw), true);
    wm.do_modal_win(&gw);
    saver.save_window_location(Some(&gw));
    if let Some(c) = grid.get_selection() {
        row = c.row;
    }
    let mut result = current;
    if let Some(t) = grid.get_cell_text_value(0, row) {
        result = framework::xglobal::atou32_hex(t.as_bytes());
    }
    drop(text);
    wm.destroy_window(&gw);
    result
}

thread_local! {
    /// This exists only in Avenue: on while a giant city's first-open replay places its lots again
    /// ([`with_giant_replay_skip_ui`]).
    static PORT_GIANT_REPLAY_SKIP_UI: Cell<bool> = const { Cell::new(false) };
}

/// This exists only in Avenue: runs `f` as a giant city's first-open replay. Its lot placements build each lot as
/// the tool always does, but skip what the tool only shows on screen while the player holds it: the lot's data view
/// (pushing and popping it filters every occupant of the city again, twice per lot), the cursor's effects, the
/// preview props and the footprint texture. No replayed placement is ever drawn. The switch goes back to what it was
/// when `f` returns or unwinds.
pub fn with_giant_replay_skip_ui<R>(f: impl FnOnce() -> R) -> R {
    /// Puts the switch back on drop, so a panicking replay never leaves it on for the city played next.
    struct Restore(bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            PORT_GIANT_REPLAY_SKIP_UI.with(|on| on.set(self.0));
        }
    }
    let _restore = Restore(PORT_GIANT_REPLAY_SKIP_UI.with(|on| on.replace(true)));
    f()
}

/// This exists only in Avenue: whether lot placements skip the tool's on-screen feedback: inside
/// [`with_giant_replay_skip_ui`], and never in deterministic runs.
pub fn giant_replay_skip_ui() -> bool {
    !framework::clock::deterministic() && PORT_GIANT_REPLAY_SKIP_UI.with(Cell::get)
}

impl ViewInputControlPlaceLot {
    /// Debug pick dialog over the candidate lot configurations, in iteration order: titled 'Lot Plop', 600x300, grid 592x258 with columns 100 and 480. The second column is the configuration's name from the lot configuration manager, or the hex id again when there is no configuration. See [`type_pick_dialog`].
    pub fn do_user_lot_configuration_type_pick(&self, id: u32) -> u32 {
        let ids: Vec<u32> = self.lot_config_ids.borrow().iter().copied().collect();
        let mgr = self.lot_config_manager.borrow().clone();
        type_pick_dialog(&TYPE_PICK_LOT, id, &ids, &mut |id, text| {
            let m = mgr.clone().expect("+0x68 (not checked)");
            if let Some(cfg) = m.get_lot_configuration(id) {
                cfg.get_name(text);
            }
        })
    }

    /// Same dialog over the building types: titled 'Building Selection', 350x300, grid 342x258 with columns 100 and 230. The second column is the building type's exemplar name.
    pub fn do_user_building_type_pick(&self, building_type: u32) -> u32 {
        let ids: Vec<u32> = self.building_types.borrow().clone();
        let bds = self.building_dev_sim.borrow().clone();
        type_pick_dialog(&TYPE_PICK_BUILDING, building_type, &ids, &mut |id, text| {
            let name = bds.clone().expect("+0xa0 (not checked)").get_exemplar_name(id);
            text.copy_from(&name);
        })
    }

    /// Creates the monopoly lot-configuration filter, which stores the flag and takes shared references to the lot configuration manager, the RM and the building development simulator. Its layout is defined with the base lot-configuration filter, outside this module.
    fn new_monopoly_filter(&self, f70: bool) -> Rc<dyn LotConfigurationFilterInterface> {
        LotConfigurationFilterMonopoly::new(f70)
    }

    /// Creates a filter that accepts lot configurations for the given building type, holding a shared reference to the lot configuration manager. Its layout is defined in the lot-configuration filter module.
    fn new_by_building_type_filter(&self, building_type: u32) -> Rc<dyn LotConfigurationFilterInterface> {
        LotConfigurationFilterByBuildingType::new(building_type)
    }

    /// The first element of the `lot_config_ids` set.
    fn first_lot_config_id(&self) -> Option<u32> {
        self.lot_config_ids.borrow().iter().next().copied()
    }

    /// Initialises the control once; returns true straight away if already initialised.
    /// Sets the ID and cursor, runs the base init, registers the six place-lot messages on the message system, and fetches the lot configuration manager and building development simulator if not yet set.
    /// With no building type requested, no configuration is requested. The monopoly configurations are fetched (only if the set is empty) and the first is used, going through the lot-configuration debug pick. The toll booth configuration enables the toll-booth flag.
    /// With a building type requested, the type is chosen (the last one selected in the view, or the first available) and the building-type debug pick runs. That type's configurations are fetched; if there are none, the control shuts down and returns false. A lot is then picked (the last one selected, via the lot-configuration pick).
    /// Then the building's cost is set from its profile, and the building preview model, grid helper and named effect are set up. The view is pushed when the push flag is set.
    /// A placement in a giant city replay ([`giant_replay_skip_ui`]) sets up none of the cursor's feedback: no effects, no preview props or texture, and no pushed view.
    pub fn init(&self) -> bool {
        if self.base.initialized.get() {
            return true;
        }
        self.base.id.set(PLACE_LOT_ID);
        self.base.cursor_id.set(PLACE_LOT_CURSOR_ID);
        self.base.init();
        if let Some(ms2) = ms2() {
            let t = self.target.borrow().clone().expect("+0x40 cIGZMessageTarget2 (stored by the owner)");
            PLACE_LOT_MESSAGES.add(&*ms2, &t);
        }
        if self.lot_config_manager.borrow().is_none() {
            *self.lot_config_manager.borrow_mut() = ctx().try_lot_configuration_manager();
        }
        if self.building_dev_sim.borrow().is_none() {
            let bds = ctx().building_development_sim();
            *self.building_dev_sim.borrow_mut() = Some(bds);
        }
        let lcm = || self.lot_config_manager.borrow().clone().expect("+0x68 null");
        let view = || self.base.view3d.borrow().clone();
        let mut skip_lots = false;
        if self.building_mode() == 0 {
            if self.lot_config_id.get() == 0 {
                if self.lot_config_ids.borrow().is_empty() {
                    let filter = self.new_monopoly_filter(self.monopoly_flag());
                    lcm().get_lot_configuration_ids_by_filter(&mut self.lot_config_ids.borrow_mut(), Some(&filter));
                    drop(filter);
                    if let Some(id) = self.first_lot_config_id() {
                        self.lot_config_id.set(id);
                    }
                } else {
                    let id = self.first_lot_config_id().expect("set +0x78 empty");
                    self.lot_config_id.set(id);
                }
                let id = self.do_user_lot_configuration_type_pick(self.lot_config_id.get());
                self.lot_config_id.set(id);
            }
            if self.lot_config_id.get() == TOLL_BOOTH_LOT_CONFIG {
                self.put_toll_booth_mode(true);
            }
        } else {
            if self.building_type.get() == 0 {
                let mut bt = 0u32;
                if let Some(v) = view() {
                    bt = v.get_last_selected_building().cast_unsigned();
                    self.building_type.set(bt);
                }
                if self.building_types.borrow().is_empty() {
                    let bds = self.building_dev_sim.borrow().clone().expect("+0xa0 null");
                    bds.get_all_building_types_vec(&mut self.building_types.borrow_mut());
                    bt = self.building_type.get();
                }
                let first = self.building_types.borrow().first().copied();
                if let Some(first) = first
                    && bt == 0
                {
                    bt = first;
                    self.building_type.set(bt);
                }
                let picked = self.do_user_building_type_pick(bt);
                self.building_type.set(picked);
                if let Some(v) = view() {
                    v.set_last_selected_building(picked);
                }
                if self.building_type.get() == 0 {
                    skip_lots = true;
                }
            }
            if !skip_lots {
                self.lot_config_ids.borrow_mut().clear();
                let filter = self.new_by_building_type_filter(self.building_type.get());
                lcm().get_lot_configuration_ids_by_filter(&mut self.lot_config_ids.borrow_mut(), Some(&filter));
                drop(filter);
                let Some(first) = self.first_lot_config_id() else {
                    self.shutdown();
                    return false;
                };
                let v = view().expect("+0x28 null");
                self.lot_config_id.set(first);
                let last = v.get_last_selected_lot().cast_unsigned();
                self.lot_config_id.set(last);
                let picked = self.do_user_lot_configuration_type_pick(last);
                self.lot_config_id.set(picked);
                if let Some(v) = view() {
                    v.set_last_selected_lot(picked);
                }
            }
        }
        // L1003bbed6
        let mut bt = self.building_type.get();
        if bt == 0
            && self.lot_config_id.get() != 0
            && let Some(lc) = lcm().get_lot_configuration(self.lot_config_id.get())
            && let Some(obj) = lc.get_primary_building_configuration_object()
        {
            let mut ids: Vec<u32> = Vec::new();
            lcm().get_object_id_array(Some(&*obj), &mut ids);
            if let Some(&first) = ids.first() {
                bt = first;
            }
        }
        if bt != 0 {
            let bds = ctx().building_development_sim();
            if let Some(profile) = bds.get_building_profile_ptr(bt) {
                self.put_building_cost(Self::profile_cost(bt, &profile));
            }
        }
        self.get_building_preview_model();
        self.create_cursor_effects();
        self.push_data_view(::av_lib::sl_accessor::view_manager);
        true
    }

    /// Creates the cursor's effects, unless they exist already: the local grid under the lot, and the effect named by
    /// `name_110`. A placement in a giant city replay ([`giant_replay_skip_ui`]) makes none, since nothing draws it.
    fn create_cursor_effects(&self) {
        if giant_replay_skip_ui() {
            return;
        }
        self.grid_helper.init();
        if self.effect_160.borrow().is_none() {
            let em = ctx().effects_manager();
            let name = self.name_110.borrow().to_char().to_owned();
            let old = self.effect_160.borrow_mut().take();
            drop(old);
            let mut e = None;
            em.create_visual_effect_by_name(&name, &mut e);
            *self.effect_160.borrow_mut() = e;
        }
    }

    /// Pushes the data view the lot shows while the tool is held (`view_id`, when it has one) on the view manager
    /// `view_manager` gives. A placement in a giant city replay ([`giant_replay_skip_ui`]) leaves it unpushed, and
    /// remembers that for [`Self::pop_data_view`]: pushing a data view filters every occupant of the city again.
    fn push_data_view(&self, view_manager: impl FnOnce() -> Option<Rc<dyn ViewManager>>) {
        if self.view_id() == 0 {
            return;
        }
        if giant_replay_skip_ui() {
            self.data_view_push_skipped.set(true);
            return;
        }
        view_manager().expect("SL::ViewManager null").push_view(self.view_id().cast_unsigned());
    }

    /// Pops the data view [`Self::push_data_view`] pushed from the view manager `view_manager` gives. A view it left
    /// unpushed is not popped, so a view of the same id another tool pushed stays on the stack.
    fn pop_data_view(&self, view_manager: impl FnOnce() -> Option<Rc<dyn ViewManager>>) {
        let push_skipped = self.data_view_push_skipped.replace(false);
        if self.view_id() == 0 || push_skipped {
            return;
        }
        view_manager().expect("SL::ViewManager null").pop_view(self.view_id().cast_unsigned());
    }

    /// The 64-bit value at offset 0x40 of the building profile, which `init` uses as the cost. The base profile covers only the first part; the rest lives in the extended building profile record under the same key, and is 0 when there is none.
    fn profile_cost(building_type: u32, _p: &BuildingOccupant_BuildingProfile) -> i64 {
        ::av_sim::building_development_simulator::BuildingDevelopmentSimulator::building_profile_ext(building_type)
            .map_or(0, |e| e.value_40)
    }

    /// Shuts the control down; returns true straight away if it was not initialised.
    /// If the helper flag is set, the view's helper is reset and its coverage recalculated; if the push flag is set, the view is popped (unless `init` left it unpushed in a giant city replay). The cursor text and cost indicator are cleared, categories are set to 0 and coverage is recalculated, and the grid helper is cleared.
    /// Lot configuration effects are released, the lot configuration manager and building development simulator are released, the six messages are removed from the message system, and then the base shutdown runs.
    pub fn shutdown(&self) -> bool {
        if !self.base.initialized.get() {
            return true;
        }
        if self.coverage_effect_active() != 0 {
            self.put_coverage_effect_active(0);
            let v = self.base.view3d.borrow().clone();
            if let Some(v) = v {
                v.get_coverage_helper().expect("GetCoverageHelper").recalc_coverage();
            }
        }
        self.pop_data_view(::av_lib::sl_accessor::view_manager);
        let v = self.base.view3d.borrow().clone().expect("+0x28 null");
        v.clear_cursor_text(PLACE_LOT_CURSOR_TEXT);
        v.clear_cost_indicator(false);
        v.get_coverage_helper().expect("GetCoverageHelper").set_categories(0);
        v.get_coverage_helper().expect("GetCoverageHelper").recalc_coverage();
        self.grid_helper.shutdown();
        self.release_lot_configuration_effects();
        let a = self.building_dev_sim.borrow_mut().take();
        drop(a);
        let b = self.lot_config_manager.borrow_mut().take();
        drop(b);
        if let Some(ms2) = ms2() {
            let t = self.target.borrow().clone().expect("+0x40 cIGZMessageTarget2 (stored by the owner)");
            PLACE_LOT_MESSAGES.remove(&*ms2, &t);
        }
        self.base.shutdown();
        true
    }

    /// Coverage radius (float), the low half of `coverage_radii`.
    fn f1d0_lo(&self) -> f32 {
        f32::from_bits(self.coverage_radii().trunc::<u32>())
    }
    /// Outer coverage radius (float), the high half of `coverage_radii`.
    fn f1d0_hi(&self) -> f32 {
        f32::from_bits((self.coverage_radii() >> 32) as u32)
    }
    fn set_f1d0(&self, lo: f32, hi: f32) {
        self.put_coverage_radii(u64::from(lo.to_bits()) | (u64::from(hi.to_bits()) << 32));
    }

    /// Fills the two coverage values from the simulator's occupant-coverage query; when the query returns false, the second value is set to 32.0.
    fn read_coverage(&self, f: impl FnOnce(&mut f32, &mut f32) -> bool) {
        let (mut lo, mut hi) = (self.f1d0_lo(), self.f1d0_hi());
        let ok = f(&mut lo, &mut hi);
        self.set_f1d0(lo, hi);
        if !ok {
            self.set_f1d0(self.f1d0_lo(), 32.0);
        }
    }

    /// The two strings that `GetBuildingPreviewModel` swaps per category: the coverage effect
    /// (`name_138`) and the inactive one (`name_110`).
    fn set_plop_effect_names(&self, coverage: &str, inactive: &str) {
        self.name_138.borrow_mut().copy_from(&EngineString::from_str(coverage));
        self.name_110.borrow_mut().copy_from(&EngineString::from_str(inactive));
    }

    /// Returns `()`; no caller uses a result.
    /// Without a lot configuration, does nothing.
    /// Without the preview prop: reads the primary object's flag byte and its position and size values, shifting x and z back by half a configuration (`cw * n * -0.5 + p`). Collects the building types, by family, of each object ID into a set. Using the first type and its key, creates a generic prop in the preview slot with flag 16, properties 0x29244db (or 0x29f013e6), occupant draw attributes {2, 1, 1, 1, 0} (not placing), coverage categories (police 1, fire 2, health 4, education 8, with their effect names), the view's coverage radius helper, group 0x1401 set to 10 and 0x1302 to 242, and a maximum of 1000. That maximum is 1 when 0xea2e078b or 0xea3209f8 is true, and 16 for ferries with 0xbd86fd3.
    /// Each object of type 1 in the configuration that has no bit 0 in its flag and a single ID becomes a preview prop in the props list, if the prop has 0x4a89fcf3 true.
    /// Without a texture: builds a square buffer (16 to 256 pixels) with the lot's outline in 0xffffffff and its interior in 0xaaffffff, and hands it to the texture binding factory.
    /// A placement in a giant city replay ([`giant_replay_skip_ui`]) makes the preview building only, which placing the lot reads, and neither the preview props nor the texture.
    pub fn get_building_preview_model(&self) {
        let lcm = self.lot_config_manager.borrow().clone().expect("+0x68 null (the original does not test)");
        let Some(lc) = lcm.get_lot_configuration(self.lot_config_id.get()) else { return };
        let pm = ctx().prop_manager();
        let terrain = ctx().terrain();
        let (mut sx, mut sz) = (0u32, 0u32);
        lc.get_size(&mut sx, &mut sz);
        if self.preview_prop.borrow().is_none() {
            // l168: unordered_set<unsigned int> (max_load_factor 1.0); l184: a chave zerada.
            let mut types: UnorderedSet<u32> = UnorderedSet::new();
            let mut key = PersistResourceKey { type_id: 0, group_id: 0, instance_id: 0 };
            if let Some(obj) = lc.get_primary_building_configuration_object() {
                // Writes only the low byte of the flag field.
                self.put_base_rotation((self.base_rotation() & !0xff) | i32::from(obj.byte_2));
                self.put_model_offset_x(obj.x);
                self.put_model_offset_y_bits(obj.y.to_bits());
                self.put_model_offset_z(obj.z);
                let n = sx.to_f32_lossy();
                self.put_model_offset_x(terrain.cell_width() * n * -0.5f32 + self.model_offset_x());
                let n = sz.to_f32_lossy();
                self.put_model_offset_z(terrain.cell_width() * n * -0.5f32 + self.model_offset_z());
                let bds = self.building_dev_sim.borrow().clone().expect("+0xa0 null");
                for &id in &obj.ids {
                    bds.get_building_types_by_family(&mut types, id);
                }
                if let Some(&first) = types.iter().next()
                    && bds.get_building_key_from_type(first, &mut key)
                {
                    let old = self.preview_prop.borrow_mut().take();
                    drop(old);
                    let mut p = None;
                    let created = pm.create_generic_prop(&mut key, &mut p);
                    *self.preview_prop.borrow_mut() = p;
                    if created {
                        self.setup_preview_building();
                    }
                }
            }
        }
        // The preview props and the footprint texture are only drawn under the cursor, and nothing draws a placement
        // in a giant city replay.
        if giant_replay_skip_ui() {
            return;
        }
        // Preview props for the configuration's objects.
        let objs = lc.get_lot_configuration_object_array();
        for obj in objs.iter() {
            if obj.kind != 1 || obj.flags_1 & 1 != 0 || obj.ids.len() != 1 {
                continue;
            }
            let id = obj.ids[0];
            if !pm.is_prop_type_valid(id) {
                continue;
            }
            let mut p = None;
            if !pm.create_prop(id, &mut p) {
                continue;
            }
            let p = p.expect("CreateProp without prop");
            let mut wanted = false;
            let occ = p.as_occupant().expect("AsOccupant null");
            occ.set_flag(16);
            let h = occ.as_property_holder().expect("AsPropertyHolder null");
            prop_bool(&*h, 0x4a89_fcf3, &mut wanted);
            if wanted {
                let h = occ.as_property_holder().expect("AsPropertyHolder null");
                ::av_lib::property::PropertyHelp::set_property_value_bool(&*h, 0x0292_44db, true);
                let h = occ.as_property_holder().expect("AsPropertyHolder null");
                ::av_lib::property::PropertyHelp::set_property_value_bool(&*h, 0x29f0_13e6, true);
                let mut pp = PreviewProp {
                    relative_rotation: obj.byte_2,
                    offset_x: obj.x,
                    offset_y_bits: obj.y.to_bits().cast_signed(),
                    offset_z: obj.z,
                    prop: p.clone(),
                };
                let n = sx.to_f32_lossy();
                let w = terrain.cell_width();
                pp.offset_x -= w * n * 0.5f32;
                let n = sz.to_f32_lossy();
                let w = terrain.cell_width();
                pp.offset_z -= w * n * 0.5f32;
                self.preview_props.borrow_mut().push(pp);
            }
            drop(p);
        }
        if self.texture_binding.borrow().is_some() {
            return;
        }
        self.build_footprint_texture(&*lc, &*terrain);
    }

    /// Runs once the generic prop has been created; see [`get_building_preview_model`].
    fn setup_preview_building(&self) {
        let prop = self.preview_prop.borrow().clone().expect("+0x178 null");
        let fire = ctx().fire_protection_sim();
        let police = ctx().police_sim();
        let res = ctx().residential_sim();
        let occ = prop.as_occupant().expect("AsOccupant null");
        occ.set_flag(16);
        let h = occ.as_property_holder().expect("AsPropertyHolder null");
        ::av_lib::property::PropertyHelp::set_property_value_bool(&*h, 0x0292_44db, true);
        let h = occ.as_property_holder().expect("AsPropertyHolder null");
        ::av_lib::property::PropertyHelp::set_property_value_bool(&*h, 0x29f0_13e6, true);
        // DrawAttributeWords {flags 2, 1.0, 1.0, 1.0, 0.0} (`l248.f0 = 2` is an int).
        let one = 1.0f32.to_bits();
        let mut attrs = [2u32, one, one, one, 0];
        self.set_prop_occupant_draw_attributes(&self.last_position(), &mut attrs, false);
        self.put_coverage_categories(0);
        let h39 = occ.as_property_holder().expect("AsPropertyHolder null");
        if police.is_police_station(Some(&occ)) {
            self.put_coverage_categories(self.coverage_categories() | 1);
            self.read_coverage(|a, b| police.get_occupant_coverage(Some(&occ), &Percentage(0.5), a, b));
            self.set_plop_effect_names("PlopMode_Police_Plop", "PlopMode_Police_Inactive");
        }
        if fire.is_fire_station(Some(&occ)) {
            self.put_coverage_categories(self.coverage_categories() | 2);
            self.read_coverage(|a, b| fire.get_occupant_coverage(Some(&occ), &Percentage(0.5), a, b));
            self.set_plop_effect_names("PlopMode_Fire_Plop", "PlopMode_Fire_Inactive");
        }
        let mut tmp = 0u32;
        if prop_u32(&*h39, 0x091b_42a2, &mut tmp) {
            self.put_coverage_categories(self.coverage_categories() | 4);
            // 0x3f333333 (0.7f).
            self.read_coverage(|a, b| res.get_occupant_coverage(Some(&occ), &Percentage(0.7), a, b));
            self.set_plop_effect_names("PlopMode_Health_Plop", "PlopMode_Health_Inactive");
        }
        if prop_u32(&*h39, 0x691b_42b3, &mut tmp) {
            self.put_coverage_categories(self.coverage_categories() | 8);
            self.read_coverage(|a, b| res.get_occupant_coverage(Some(&occ), &Percentage(0.7), a, b));
            self.set_plop_effect_names("PlopMode_Education_Plop", "PlopMode_Education_Inactive");
        }
        let view = || self.base.view3d.borrow().clone().expect("+0x28 null");
        let helper = view().get_coverage_helper().expect("GetCoverageHelper null");
        helper.set_categories(self.coverage_categories());
        let helper = view().get_coverage_helper().expect("GetCoverageHelper null");
        helper.recalc_coverage();
        if occ.is_occupant_group(0x1401) {
            self.put_view_id(10);
        } else if occ.is_occupant_group(0x1302) {
            self.put_view_id(242);
        }
        self.put_placements_left(1000);
        if prop_u32(&*h39, 0xea2e_078b, &mut tmp) {
            self.put_placements_left(1);
        } else {
            // l104 is not initialized in the original; it only holds when GetPropertyValue is true.
            let mut b = false;
            if prop_bool(&*h39, 0xea32_09f8, &mut b) && b {
                self.put_placements_left(1);
            }
        }
        let mut ferry = 0u8;
        if prop_u8(&*h39, 0x0bd8_6fd3, &mut ferry) {
            let traffic = ctx().traffic_sim();
            let n = traffic.get_ferry_terminal_count(TrafficSimulator_FerryType(u32::from(ferry)));
            self.put_placements_left(16i32.wrapping_sub(n));
        }
    }

    /// Builds the outline texture from a buffer created by the graphics system. The side is the lot's cell count times the cell width, truncated to an integer.
    /// The texture side is 16, 32, 64, 128 or 256. Above 256 the scale is `(n << 8) / m`. The result is stored as a float.
    /// The buffer is initialised at 32 bits per pixel, filled with 0, then given two rectangle fills of the outline and interior colours, with lock and unlock flags 0x8001.
    /// When locked with flag 0x8040, a texture buffer description {1, 1, side, side, 3, 1, bits} is passed to the binding factory's `GetBinding`.
    /// Then shuts down and releases the buffer.
    fn build_footprint_texture(&self, lc: &dyn LotConfigurationInterface, terrain: &dyn TerrainInterface) {
        let gs = ctx().gs();
        let gs = gs;
        // The graphics system's `create_buffer` never fails, so the `expect` cannot trigger.
        let buf: Rc<dyn graphic::BufferInterface> = gs.create_buffer().expect("SL::spGS->CreateBuffer");
        let (mut nx, mut nz) = (0u32, 0u32);
        lc.get_size(&mut nx, &mut nz);
        let cvt64 = |f: f32| -> u32 {
            // cvttss2si %xmm0, %rax: out of range gives 0x8000000000000000 (low 32 = 0).
            if f.is_nan() || f >= 9.223_372e18 || f < -9.223_372e18 { 0 } else { (f.trunc_sat::<i64>()).trunc::<u32>() }
        };
        let v = nx.to_f32_lossy();
        let mut l100 = cvt64(terrain.cell_width() * v);
        let v = nz.to_f32_lossy();
        let mut l104 = cvt64(terrain.cell_width() * v);
        let m = if l100 < l104 { l104 } else { l100 };
        let size: u32 = if m >= 257 {
            self.put_texture_side(m.to_f32_lossy());
            l100 = (l100 << 8) / m;
            l104 = (l104 << 8) / m;
            256
        } else {
            let s = if m < 17 {
                16
            } else if m < 33 {
                32
            } else if m < 65 {
                64
            } else if m < 129 {
                128
            } else {
                256
            };
            self.put_texture_side(s.to_f32_lossy());
            s
        };
        if buf.init(size, size, graphic::BufferColorType::new(9, 0x20)) {
            if buf.lock(0x8001) {
                buf.fill_all(0, None);
                let a = size.wrapping_sub(l100) >> 1;
                let b = size.wrapping_sub(l104) >> 1;
                buf.fill_ltrb(
                    0xffff_ffff,
                    a.cast_signed(),
                    b.cast_signed(),
                    size.wrapping_sub(a).cast_signed(),
                    size.wrapping_sub(b).cast_signed(),
                    None,
                );
                let a = a.wrapping_add(2);
                let b = b.wrapping_add(2);
                buf.fill_ltrb(
                    0xaaff_ffff,
                    a.cast_signed(),
                    b.cast_signed(),
                    size.wrapping_sub(a).cast_signed(),
                    size.wrapping_sub(b).cast_signed(),
                    None,
                );
                buf.unlock(0x8001);
            }
            if buf.lock(0x8040) {
                let bits = buf.get_color_surface_bits();
                let factory = av_iface::prelude::ctx()
                    .try_texture_binding_factory_service()
                    .expect("cIS3DTextureBindingFactory null (the original does not test)");
                // The original passes the pointer to the texels; the buffer stays locked during the call.
                // SAFETY: `bits` points to `size * size` 32-bit texels of the locked buffer, which
                // lives until the Shutdown below; the factory reads the data inside GetBinding.
                let data: &'static [u8] = unsafe { std::slice::from_raw_parts(bits, (size * size * 4) as usize) };
                let info = ::av_scene3d::texture_binding::TextureBufferInfo {
                    frames: 1,
                    levels: 1,
                    width: size,
                    height: size,
                    format: 3,
                    data_type: 1,
                    level_data: vec![data],
                };
                let old = self.texture_binding.borrow_mut().take();
                drop(old);
                let mut tb = None;
                factory.get_binding_by_buffer_info(&info, &mut tb);
                *self.texture_binding.borrow_mut() = tb;
                buf.unlock(0x8040);
            }
            buf.shutdown();
        }
    }

    /// Shows constraint feedback for the given position. Without a configuration it returns without touching the effects.
    /// When the lot's centre and cell coverage are valid, each object of type 5 gets a blue `selection_blue` rectangle and each object of type 6 a red `selection_red` one (see `constraint_params`). The effect vectors grow one at a time, each new effect gets its rectangle as float params and is started.
    /// Afterwards every effect beyond those used in this call is stopped. When the lot does not fit, all of them are stopped.
    pub fn set_constraint_feedback(&self, pos: &Vector3) {
        let mgr = self.lot_config_manager.borrow().clone().expect("+0x68 null");
        let Some(lc) = mgr.get_lot_configuration(self.lot_config_id.get()) else {
            return;
        };
        let objs = lc.get_lot_configuration_object_array();
        let (mut ox, mut oz) = (0f32, 0f32);
        let mut rect = GridRect { x1: 0, y1: 0, x2: 0, y2: 0 };
        let (mut blue, mut red) = (0usize, 0usize);
        if self.get_lot_center_and_cell_coverage(
            self.rotation.get().cast_signed(),
            pos.x,
            pos.z,
            &mut ox,
            &mut oz,
            &mut rect,
        ) {
            let (mut cx, mut cz) = (0u32, 0u32);
            lc.get_size(&mut cx, &mut cz);
            // Takes the city from the context and holds it for the loop, releasing it afterward;
            // a null city with objects present falls through to the fallback call.
            let city = ctx().try_city();
            let (mut carry_blue, mut carry_red) = (ConstraintCarry::default(), ConstraintCarry::default());
            for obj in objs.iter() {
                let (list, idx, carry, name) = match obj.kind {
                    6 => (&self.effects_198, &mut red, &mut carry_red, "selection_red"),
                    5 => (&self.effects_180, &mut blue, &mut carry_blue, "selection_blue"),
                    _ => continue,
                };
                let city = city.as_deref().expect("SL::spCity null");
                let params = self.constraint_params(city, obj, cx, cz, &rect, carry);
                Self::show_constraint_effect(list, *idx, name, &params);
                *idx += 1;
            }
        }
        let stop = VisualEffectTransitionType(0);
        for (list, from) in [(&self.effects_180, blue), (&self.effects_198, red)] {
            let mut i = from;
            loop {
                let Some(e) = list.borrow().get(i).cloned() else { break };
                if let Some(e) = e {
                    e.stop(stop);
                }
                i += 1;
            }
        }
    }

    /// The rectangle of a constraint object in city cells. The minimum corner comes from the cell of the object's position plus 8.0 on each axis, and the maximum corner from the cell of its far position plus 8.0, minus one.
    /// The size is cells minus one, without swapping for rotation. The rotation picks the order of offsets from lookup tables.
    /// The result is the float rectangle {x1 + a, y1 + b, x1 + c + 1, y1 + d + 1}.
    fn constraint_params(
        &self,
        city: &dyn CityInterface,
        obj: &::av_networks::lot_configuration::LotConfigurationObject,
        cx: u32,
        cz: u32,
        rect: &GridRect<i32>,
        carry: &mut ConstraintCarry,
    ) -> [f32; 4] {
        let eight = f32::from_bits(0x4100_0000);
        let (mut x1, mut z1) = (0i32, 0i32);
        city.position_to_cell(obj.rect_18 + eight, obj.rect_1c + eight, &mut x1, &mut z1);
        let (mut x2, mut z2) = (0i32, 0i32);
        city.position_to_cell(obj.rect_10 + eight, obj.rect_14 + eight, &mut x2, &mut z2);
        let (x2, z2) = (x2.wrapping_sub(1), z2.wrapping_sub(1));
        let rot = self.rotation.get();
        if rot <= 3 {
            let sx = (cx.cast_signed()).wrapping_sub(1);
            let sz = (cz.cast_signed()).wrapping_sub(1);
            match rot {
                0 => {
                    carry.a = sx.wrapping_sub(x2);
                    carry.c = sx.wrapping_sub(x1);
                    carry.b = sz.wrapping_sub(z2);
                    carry.d = sz.wrapping_sub(z1);
                }
                1 => {
                    carry.a = z1;
                    carry.b = sx.wrapping_sub(x2);
                    carry.d = sx.wrapping_sub(x1);
                    carry.c = z2;
                }
                2 => {
                    carry.a = x1;
                    carry.b = z1;
                    carry.d = z2;
                    carry.c = x2;
                }
                _ => {
                    carry.b = x1;
                    carry.a = sz.wrapping_sub(z2);
                    carry.c = sz.wrapping_sub(z1);
                    carry.d = x2;
                }
            }
        }
        // The common end: adds the rectangle's origin, builds the four floats, and keeps the state that the next iteration reads again when the rotation is greater than 3.
        carry.a = carry.a.wrapping_add(rect.x1);
        carry.b = carry.b.wrapping_add(rect.y1);
        let p = [
            carry.a.to_f32_lossy(),
            carry.b.to_f32_lossy(),
            rect.x1.wrapping_add(carry.c).wrapping_add(1).to_f32_lossy(),
            rect.y1.wrapping_add(carry.d).wrapping_add(1).to_f32_lossy(),
        ];
        carry.c = rect.x1.wrapping_add(carry.c);
        carry.d = rect.y1.wrapping_add(carry.d);
        p
    }

    /// Grows the effect vector one at a time up to `idx`. Each time it releases the last effect if there is one, then creates the visual effect by name on it.
    /// With an effect, sets its float params (12, params, 4) and starts it.
    fn show_constraint_effect(
        list: &RefCell<Vec<Option<Rc<dyn VisualEffectInterface>>>>,
        idx: usize,
        name: &str,
        params: &[f32; 4],
    ) {
        loop {
            let len = list.borrow().len();
            if len > idx {
                break;
            }
            list.borrow_mut().resize(len + 1, None);
            let em = ctx().effects_manager();
            let old = list.borrow_mut().last_mut().and_then(Option::take);
            drop(old);
            let mut e = None;
            em.create_visual_effect_by_name(name, &mut e);
            *list.borrow_mut().last_mut().expect("resize") = e;
        }
        let e = list.borrow()[idx].clone();
        if let Some(e) = e {
            e.set_float_params(VisualEffectParamType(12), params);
            e.start(VisualEffectTransitionType(0));
        }
    }

    /// Without `show`: hides the local grid, stops the running coverage, outline and arrow effects, and removes the preview props (attrs {2, 1, 1, 1, 0}, not placing). Then stops and releases the constraint effect vectors, from last to first.
    /// With `show`: places the local grid at the position, visible unless the terrain view shows its own grid.
    /// Sets the coverage effect's scale to twice a stored value.
    /// Recreates the outline effect (`building_footprint_ok` or `building_footprint_notok`) when `ok` changes from its last value, using the footprint texture as parameter 6. It is rotated by rotation times pi/2 and scaled by the texture side times 0.99999.
    /// Moves the `Lot_Direction_Arrow` arrow to the front of the lot, set back by `cw * z / 2 - 6`.
    /// Places the props with attrs {3, 4 - ok, 1, 1, 1, 0.4}, then calls `set_constraint_feedback`.
    /// At the end, if `ok` changed, sets the cursor to 0x417ee36b when ok, or 0x88e70b76 when not.
    pub fn set_visual_user_feedback(&self, ok: bool, show: bool, pos: &Vector3) {
        let stop = VisualEffectTransitionType(0);
        if show {
            let terrain = ctx().terrain();
            let view = terrain.get_view().expect("cISTETerrain::GetView null (the original does not test)");
            self.grid_helper.set_position(pos);
            self.grid_helper.show_effect(!view.get_display_grid_flag());
            let e160 = self.effect_160.borrow().clone();
            if let Some(e) = e160 {
                let r = self.f1d0_hi();
                if r > 0.0f32 {
                    let scale = r + r;
                    // ucomiss with 1.0: equal gives 1, otherwise 3.
                    let f1 = if scale == 1.0f32 { 1 } else { 3 };
                    e.set_source_transform(&effect_transform(2, f1, pos, scale));
                    if !e.is_started() {
                        e.start(stop);
                    }
                }
            }
            let fdc = self.feedback_ok() != 0;
            let em = || ctx().effects_manager();
            // The outline.
            if ok != fdc || self.effect_168.borrow().is_none() {
                let old = self.effect_168.borrow_mut().take();
                if let Some(old) = old
                    && old.is_started()
                {
                    old.stop(stop);
                }
                let name = if ok { "building_footprint_ok" } else { "building_footprint_notok" };
                let mut e = None;
                em().create_visual_effect_by_name(name, &mut e);
                *self.effect_168.borrow_mut() = e;
                let e = self.effect_168.borrow().clone();
                if let Some(e) = e {
                    let tb = self.texture_binding.borrow().clone();
                    if let Some(tb) = tb {
                        let p = Rc::as_ptr(&tb) as *mut std::ffi::c_void;
                        e.set_void_params(VisualEffectParamType(6), &[p]);
                    }
                }
            }
            let e168 = self.effect_168.borrow().clone();
            if let Some(e) = e168 {
                let lcm = self.lot_config_manager.borrow().clone().expect("+0x68 null");
                if let Some(lc) = lcm.get_lot_configuration(self.lot_config_id.get()) {
                    let (mut x, mut z) = (0u32, 0u32);
                    lc.get_size(&mut x, &mut z);
                    // The scale factor 0.99999 is the float with bits 0x3f7fff58.
                    let scale = self.texture_side() * f32::from_bits(0x3f7f_ff58);
                    let f1 = if scale == 1.0f32 { 5 } else { 7 };
                    let angle =
                        (self.rotation.get().cast_signed()).to_f32_lossy() * f32::from_bits(0x4049_0fd0) * 0.5f32;
                    let mut t = rotation_y_transform(angle, pos, scale);
                    t.generation = 3;
                    t.flags = f1;
                    e.set_source_transform(&t);
                    if !e.is_started() {
                        e.start(stop);
                    }
                }
            }
            // The arrow.
            if ok != fdc || self.effect_170.borrow().is_none() {
                let old = self.effect_170.borrow_mut().take();
                if let Some(old) = old
                    && old.is_started()
                {
                    old.stop(stop);
                }
                let mut e = None;
                em().create_visual_effect_by_name("Lot_Direction_Arrow", &mut e);
                *self.effect_170.borrow_mut() = e;
            }
            let e170 = self.effect_170.borrow().clone();
            if let Some(e) = e170 {
                let lcm = self.lot_config_manager.borrow().clone().expect("+0x68 null");
                if let Some(lc) = lcm.get_lot_configuration(self.lot_config_id.get()) {
                    let (mut px, py, mut pz) = (pos.x, pos.y, pos.z);
                    let (mut x, mut z) = (0u32, 0u32);
                    lc.get_size(&mut x, &mut z);
                    let n = z.to_f32_lossy();
                    // Converted through a 64-bit truncation into 32 bits, then read back as unsigned.
                    let f = terrain.cell_width() * n * 0.5f32 + -6.0f32;
                    let off = if f.is_nan() || f >= 9.223_372e18 || f < -9.223_372e18 {
                        0u32
                    } else {
                        (f.trunc_sat::<i64>()).trunc::<u32>()
                    };
                    let off = off.to_f32_lossy();
                    let rot = self.rotation.get();
                    match rot {
                        0 => pz -= off,
                        1 => px += off,
                        2 => pz += off,
                        3 => px -= off,
                        _ => {}
                    }
                    // The angle is the rotation times -3.14159 times 0.5, computed in double and rounded to float.
                    let angle = (f64::from(rot.cast_signed()) * -3.14159f64 * 0.5f64).to_f32_lossy();
                    let mut t = rotation_y_transform(angle, &Vector3 { x: px, y: py, z: pz }, 1.0);
                    // `movw $0x502`.
                    t.generation = 2;
                    t.flags = 5;
                    e.set_source_transform(&t);
                    if !e.is_started() {
                        e.start(stop);
                    }
                }
            }
            if self.preview_prop.borrow().is_some() {
                // f0 = 3, f1 = 4 - ok (bytes 2..3 da pilha: 0 no port), 1, 1, 1, 0.4.
                let one = 1.0f32.to_bits();
                let mut attrs = [3u32 | ((4 - u32::from(ok)) << 8), one, one, one, 0.4f32.to_bits()];
                self.set_prop_occupant_draw_attributes(pos, &mut attrs, true);
            }
            self.set_constraint_feedback(pos);
        } else {
            self.grid_helper.show_effect(false);
            for slot in [&self.effect_160, &self.effect_168, &self.effect_170] {
                let e = slot.borrow().clone();
                if let Some(e) = e
                    && e.is_started()
                {
                    e.stop(stop);
                }
            }
            if self.preview_prop.borrow().is_some() {
                // `movw $2` at DrawAttributeWords+0 (bytes 2..3 keep whatever was on the stack;
                // the port uses 0).
                let one = 1.0f32.to_bits();
                let mut attrs = [2u32, one, one, one, 0];
                self.set_prop_occupant_draw_attributes(pos, &mut attrs, false);
            }
            for v in [&self.effects_180, &self.effects_198] {
                let mut i = 0;
                while i < v.borrow().len() {
                    let e = v.borrow()[i].clone();
                    if let Some(e) = e {
                        e.stop(stop);
                    }
                    i += 1;
                }
                // Release from last to first (the `clear` of the AutoRefCount vector).
                loop {
                    let last = v.borrow_mut().pop();
                    match last {
                        Some(e) => drop(e),
                        None => break,
                    }
                }
            }
        }
        if ok != (self.feedback_ok() != 0) {
            ViewInputControlInterface::set_cursor_by_id(&self.base, if ok { 0x417e_e36b } else { 0x88e7_0b76 });
        }
    }

    /// Tries the four orientations (0..3) from `pos`. For each, it finds the lot's centre and cell coverage. An orientation only scores if the lot fits: the plop check must return 8 and the demolition check must pass. Its score is the lot's facing street count, or -8 otherwise.
    /// Keeps the best score (strictly greater, starting from -1000) and the current orientation. It keeps the best if the current one scores 0 and the best is above 0, or if the current one loses by more than 4. Otherwise it keeps the current one.
    /// Returns whether any orientation passed the tests.
    /// The rectangle starts as zeros, so it is never uninitialised.
    pub fn get_automatic_facing_and_cell_coverage(
        &self,
        lot_config: &Rc<dyn LotConfigurationInterface>,
        pos: &mut Vector3,
        facing: &mut i32,
        rect: &mut GridRect<i32>,
    ) -> bool {
        let lm = ctx().try_lot_manager();
        let none = Vector3 { x: 0.0, y: 0.0, z: 0.0 };
        // -1000 in both rectangles (the `-nan(0x3ffc18)` of the original code are 0xfffffc18).
        let mut best_rect = GridRect { x1: -1000, y1: -1000, x2: -1000, y2: -1000 };
        let mut cur_rect = best_rect;
        let (mut best_x, mut best_z) = (pos.x, pos.z);
        let (mut cur_x, mut cur_z) = (pos.x, pos.z);
        let mut best_score: i32 = -1000;
        let mut best_facing: i32 = 0;
        let mut cur_score: i32 = 0;
        let mut any = false;
        let mut r = GridRect { x1: 0, y1: 0, x2: 0, y2: 0 };
        let mut f: i32 = 0;
        loop {
            let (mut ox, mut oz) = (0.0f32, 0.0f32);
            let score = if self.get_lot_center_and_cell_coverage(f, pos.x, pos.z, &mut ox, &mut oz, &mut r) {
                let lm = lm.as_ref().expect("SL::spLotManager null");
                if lm.can_create_plopped_lot(r, f, Some(lot_config)) == 8 {
                    if self.can_demolish_lot(None, &none, 0, &r, None) {
                        any = true;
                        self.get_lot_facing_street_count(&r, &**lot_config, &Vector3 { x: ox, y: 0.0, z: oz }, f)
                    } else {
                        -8
                    }
                } else {
                    -8
                }
            } else {
                -8
            };
            if score > best_score {
                best_rect = r;
                best_x = ox;
                best_z = oz;
                best_score = score;
                best_facing = f;
            }
            if f == self.current_facing() {
                cur_rect = r;
                cur_x = ox;
                cur_z = oz;
                cur_score = score;
            }
            if f == 3 {
                break;
            }
            f += 1;
        }
        let take_best = (cur_score == 0 && best_score > 0) || cur_score < best_score.wrapping_sub(4);
        *facing = if take_best { best_facing } else { self.current_facing() };
        *rect = if take_best { best_rect } else { cur_rect };
        if take_best {
            pos.x = best_x;
            pos.z = best_z;
        } else {
            pos.x = cur_x;
            pos.z = cur_z;
        }
        any
    }

    /// Zeroes the outputs: rectangle -1 and an empty message. Without a configuration, returns false.
    /// Computes the lot's centre and cell coverage into `fits`; if that fails, returns false. If the centre (truncated) lies inside the placed rectangle, returns false.
    /// The cost is the stored cost field plus the lot's developer cost, or 0 when there is no stored cost.
    /// The plop result goes to `result`. Values 0 to 7 set the message and return false. Value 8 checks demolition: if it passes, the demolition cost is added and the result is true; if it fails, the message is set and the result is false. Other values return false.
    #[allow(clippy::too_many_arguments)]
    pub fn can_place_lot(
        &self,
        pos: &Vector3,
        facing: i32,
        rect: &mut GridRect<i32>,
        fits: &mut bool,
        cost: &mut i64,
        result: &mut i32,
        msg: &mut EngineString,
    ) -> bool {
        *rect = GridRect { x1: -1, y1: -1, x2: -1, y2: -1 };
        *fits = false;
        *cost = 0;
        *result = 0;
        *msg = EngineString::new();
        let lcm = self.lot_config_manager.borrow().clone().expect("+0x68 null");
        let Some(lc) = lcm.get_lot_configuration(self.lot_config_id.get()) else {
            return false;
        };
        let (mut ox, mut oz) = (pos.x, pos.z);
        let ok = self.get_lot_center_and_cell_coverage(facing, pos.x, pos.z, &mut ox, &mut oz, rect);
        *fits = ok;
        if !ok {
            return false;
        }
        let cx = cvttss2si(ox);
        if self.placed_rect_x1().cast_signed() <= cx {
            let cz = cvttss2si(oz);
            if self.placed_rect_z1() <= cz && self.placed_rect_x2() >= cx && self.placed_rect_z2() >= cz {
                return false;
            }
        }
        let base = self.building_cost();
        *cost = if base == 0 {
            0
        } else {
            let bds = ctx().building_development_sim();
            let ld = bds.get_lot_developer().expect("GetLotDeveloper null");
            ld.get_lot_development_cost(rect).wrapping_add(base)
        };
        let lm = ctx().lot_manager();
        let r = lm.can_create_plopped_lot(*rect, facing, Some(&lc));
        *result = r;
        let instance = match r {
            0..=7 => CAN_PLACE_LOT_TEXT[r.wrap::<usize>()],
            8 => {
                let mut demolish = 0i64;
                if self.can_demolish_lot(None, pos, 0, rect, Some(&mut demolish)) {
                    *cost = cost.wrapping_add(demolish);
                    return true;
                }
                CAN_PLACE_LOT_TEXT_DEMOLISH
            }
            _ => return false,
        };
        let s = ::av_lib::sl_string::SLString::from_ids(CAN_PLACE_LOT_TEXT_GROUP, instance, true);
        *msg = EngineString::from_str(s.string.as_str());
        false
    }

    /// Sets the toll booth's lot and orientation to 2, centres `pos` in its cell, and makes a rectangle of 1 by 2 cells with `pos.z += 8`.
    /// The network piece of the cell sets the type: the first of 0, 2, 6 or 12 that `IsOfType` accepts. If none matches, returns false. That network bit must be the only one in the masked network flags.
    /// Of the edges (one byte per side): no side may have type 1 or 3, exactly two must have type 2, and bit 2 of each byte gives the direction.
    /// A street (type 0) and the other types adjust the rectangle and `pos` according to a case table. The lot comes from the toll booth lot table for the network type, and the result is `SeekCompatibleNetworks(r, 2, t)`.
    pub fn pick_toll_booth_lot_and_orientation(
        &self,
        lot: &mut u32,
        facing: &mut i32,
        pos: &mut Vector3,
        rect: &mut GridRect<i32>,
    ) -> bool {
        *lot = TOLL_BOOTH_LOT_CONFIG;
        *facing = 2;
        let city = ctx().city();
        let (mut x, mut z) = (0i32, 0i32);
        city.position_to_cell(pos.x, pos.z, &mut x, &mut z);
        let city = ctx().city();
        city.cell_center_to_position(x, z, &mut pos.x, &mut pos.z);
        *rect = GridRect { x1: x, y1: z, x2: x, y2: z.wrapping_add(1) };
        pos.z += 8.0f32;
        let net = ctx().traffic_network_map();
        let Some(occ) = net.find_network_occupant_of_type(x, z, TOLL_BOOTH_NETWORK_MASK, true) else {
            return false;
        };
        let t: u32 = if occ.is_of_type(NetworkManager_eNetworkType(0)) {
            0
        } else if occ.is_of_type(NetworkManager_eNetworkType(2)) {
            2
        } else if occ.is_of_type(NetworkManager_eNetworkType(6)) {
            6
        } else if occ.is_of_type(NetworkManager_eNetworkType(12)) {
            12
        } else {
            return false;
        };
        let flags = occ.get_network_flag() & 0x1f4f;
        if flags != ((1u32 << t) & flags) {
            return false;
        }
        let mut edges = occ.get_edge_types_flag(NetworkManager_eNetworkType(t)).cast_unsigned();
        let mut two = [false; 4];
        let mut dir = [false; 4];
        let mut count = 0;
        for i in 0..4 {
            let e = edges & 3;
            if (e | 2) == 3 {
                return false;
            }
            two[i] = e == 2;
            count += i32::from(e == 2);
            dir[i] = (edges.trunc::<u8>() >> 2) & 1 != 0;
            edges >>= 8;
        }
        if count != 2 {
            return false;
        }
        match ((t.trunc::<u8>()).wrapping_add(4) & 0xe) >> 1 {
            0 | 3 | 5 => {
                if two[0] && two[2] {
                    *facing = 1;
                    if dir[1] {
                        *rect = GridRect { x1: x, y1: z.wrapping_sub(1), x2: x.wrapping_add(1), y2: z };
                        pos.x += 8.0f32;
                        pos.z += -16.0f32;
                    } else {
                        *rect = GridRect { x1: x, y1: z, x2: x.wrapping_add(1), y2: z.wrapping_add(1) };
                        pos.x += 8.0f32;
                    }
                } else if two[1] && two[3] {
                    *facing = 2;
                    if dir[0] {
                        *rect = GridRect { x1: x.wrapping_sub(1), y1: z, x2: x, y2: z.wrapping_add(1) };
                        pos.x -= 8.0f32;
                    } else {
                        *rect = GridRect { x1: x, y1: z, x2: x.wrapping_add(1), y2: z.wrapping_add(1) };
                        pos.x += 8.0f32;
                        pos.z -= 16.0f32;
                    }
                } else {
                    return false;
                }
            }
            2 => {
                if two[0] && two[2] {
                    *facing = 1;
                    *rect = GridRect { x1: x, y1: z, x2: x.wrapping_add(1), y2: z };
                    pos.x += 8.0f32;
                    pos.z += -8.0f32;
                } else if two[1] && two[3] {
                    *facing = 2;
                    *rect = GridRect { x1: x, y1: z, x2: x, y2: z.wrapping_add(1) };
                } else {
                    return false;
                }
            }
            _ => return false,
        }
        *lot = TOLL_BOOTH_LOT_CONFIG_FOR_NETWORK_TYPE[t as usize];
        self.seek_compatible_networks(rect, 2, t.cast_signed())
    }

    /// Same configuration: does nothing.
    /// Otherwise releases the current configuration's effects, stores the new id, and rebuilds the building preview model.
    pub fn change_lot_configuration(&self, id: u32) {
        if self.lot_config_id.get() == id {
            return;
        }
        self.release_lot_configuration_effects();
        self.lot_config_id.set(id);
        self.get_building_preview_model();
    }
}

// ------------------------------------------------------------------ R10-O0-02

/// Keyboard accelerator commands that rotate the lot.
pub const PLACE_LOT_CMD_ROTATE_CW: u32 = 0x6a93_5cd5;
pub const PLACE_LOT_CMD_ROTATE_CCW: u32 = 0x6a93_5cd1;
/// Building property that asks for the water connection.
const PIPE_CONNECTION_PROPERTY: u32 = 0x88ed_3303;
/// Occupant groups that change the lot's zone type.
const OCCUPANT_GROUP_1508: u32 = 0x1508;
const OCCUPANT_GROUP_1509: u32 = 0x1509;
/// Click sound played when the lot was not placed.
const PLACE_LOT_FAIL_SOUND: (u32, u32) = (0xea45_1903, 0xaa62_c9d5);
/// The names of the placement effects.
const PLACEMENT_EFFECTS: [&str; 4] =
    ["placement_effects_1x1", "placement_effects_2x2", "placement_effects_3x3", "placement_effects_4x4"];
/// Margin applied to the placed rectangle on mouse down: 2, 2, -2, -2.
const PLACED_RECT_MARGIN: [f32; 4] = [2.0, 2.0, -2.0, -2.0];
/// Threshold for a position change on mouse move.
const MOVE_EPSILON: f32 = 0.0001;

/// A cell region with the rectangle's cells all marked, as placing the lot builds it. Width is x2 + 1 - x1 and height is y2 + 1 - y1. Each row uses ceil(height / 32) words, all set to 0xffffffff.
fn full_region(rect: &GridRect<i32>) -> CellRegion<i32> {
    let w = (rect.x2 + 1).wrapping_sub(rect.x1).cast_unsigned();
    let h = (rect.y2 + 1).wrapping_sub(rect.y1).cast_unsigned();
    let words = (h >> 5) + u32::from(h & 31 != 0);
    CellRegion::<i32> {
        bounds: *rect,
        unused_10: 0,
        width: w,
        height: h,
        row_word_count: words,
        rows: (0..w).map(|_| vec![u32::MAX; words as usize]).collect(),
    }
}

/// The rotation about y used for the feedback. It takes the sine and cosine of the angle and multiplies the identity by the rotation in float, with explicit zeros.
/// Position and scale are set on the transform's position and scale fields.
fn rotation_y_transform(angle: f32, pos: &Vector3, scale: f32) -> Transform {
    let (s, c) = sincosf_x86(angle);
    let c0 = c * 0.0f32;
    let s0 = 0.0f32 * s;
    let row = |x, y, z| Vector3 { x, y, z };
    Transform {
        generation: 0,
        flags: 0,
        rot: Matrix3 { rows: [row(c - s0, 0.0, s + c0), row(c0 - s0, 1.0, c0 + s0), row(c0 - s, 0.0, s0 + c)] },
        trans_scale: [pos.x, pos.y, pos.z, scale],
    }
}

/// Sine and cosine of a placement angle, as the `x86_64` libm's `sincosf` gives them: the host's `sin_cos` agrees at
/// the eight angles of rotations 0 to 3 but misses by one ulp at others.
fn sincosf_x86(a: f32) -> (f32, f32) {
    framework::x86_libm::sincosf(a)
}

use av_iface::get_property_value as prop_u32;

use av_iface::get_property_value as prop_bool;

use av_iface::get_property_value as prop_u8;
use framework::cast::*;

/// The transform given to the effects: identity rotation, position as the translation, and the scale.
fn effect_transform(generation: u8, flags: u8, pos: &Vector3, scale: f32) -> Transform {
    let row = |x, y, z| Vector3 { x, y, z };
    Transform {
        generation,
        flags,
        rot: Matrix3 { rows: [row(1.0, 0.0, 0.0), row(0.0, 1.0, 0.0), row(0.0, 0.0, 1.0)] },
        trans_scale: [pos.x, pos.y, pos.z, scale],
    }
}

/// Posts a sound event with the two given values and zeros for the rest.
fn ss_play(ss: &dyn sl::SndSysInterface, a: u32, b: u32) {
    sl::ss_post_event_data(ss, a, b, 0, 0, 0);
}

impl ViewInputControlPlaceLot {
    /// Flushes the input message queue of the window manager, the same one the base uses.
    /// The base stores the window manager as a `dyn Object`; this calls `av_win::services::wm`, which is the
    /// same object.
    fn flush_wm_input(&self) {
        if self.base.wm.borrow().is_some()
            && let Some(wm) = av_win::services::wm()
        {
            wm.flush_input_message_queue();
        }
    }

    /// Creates a pipe connection occupant, or a subway one when `subway` is set. It adds a reference, sets its position, initialises it, attaches the building's occupant, and inserts it into the occupant manager at index 0. The insert result is not checked. Then it releases the local reference.
    fn insert_connection_occupant(&self, subway: bool, pos: &[f32; 3], building: &Rc<dyn OccupantInterface>) {
        use ::av_networks::underground_connection_occupant_com::UndergroundConnectionOccupantCom;
        let c = if subway {
            UndergroundConnectionOccupantCom::new_subway()
        } else {
            UndergroundConnectionOccupantCom::new_pipe()
        };
        let occ: Rc<dyn OccupantInterface> = c.clone();
        // Holds a reference to the new occupant around the insert. The occupant's final cleanup runs when its count reaches zero.
        framework::refcount::add_ref(&*occ); // Adds a reference to the new occupant.
        occ.set_position(pos);
        occ.init();
        c.base().set_building_occupant(&occ, Some(building));
        ctx().occupant_manager().insert_occupant(Some(&occ), 0);
        framework::refcount::release(&*occ); // Releases the reference taken for the occupant.
    }

    /// Only handled when the view is on top and the key matches the view's accelerator. The rotate-clockwise command adds 1 to the rotation, and the other rotate command adds 3, each taken modulo 4. Because the remainder keeps the sign, the result is adjusted to 0..3. The rotation is stored in both rotation fields.
    /// Then updates the mouse move at the last recorded position with flag 0x100, and refreshes the visual feedback.
    /// Other commands return false.
    pub fn on_key_down(&self, vkey: u32, modifiers: u32) -> bool {
        if !self.base.is_on_top(std::ptr::from_ref::<Self>(self).cast::<u8>()) {
            return false;
        }
        let view = self.base.view3d.borrow().clone().expect("+0x28 null");
        let Some(acc) = view.get_key_accelerator() else {
            return false;
        };
        let Some(cmd) = acc.test_for_accelerator_key_cmd(vkey, modifiers, true) else {
            return false;
        };
        let n: i32 = match cmd {
            PLACE_LOT_CMD_ROTATE_CW => 1,
            PLACE_LOT_CMD_ROTATE_CCW => 3,
            _ => return false,
        };
        let r = self.rotation.get().cast_signed();
        let v = r.wrapping_add(n);
        let bias = ((v >> 31).cast_unsigned() >> 30).cast_signed();
        let rot = v.wrapping_sub(v.wrapping_add(bias) & -4);
        self.rotation.set(rot.cast_unsigned());
        self.put_current_facing(rot);
        self.on_mouse_move(self.mouse_x.get().cast_signed(), self.mouse_z(), 0x100);
        self.set_visual_user_feedback(self.feedback_ok() != 0, self.feedback_fits() != 0, &self.last_position());
        true
    }

    /// Sets the rectangle to -1. If the stored cost is the sentinel -100000, computes the cost with `can_place_lot`; if that returns false, so does this, and otherwise the cost is stored. If the stored cost is set, uses it and the result starts false.
    /// Without a configuration, returns that result.
    /// Toll booth: picks the lot and orientation, centres the position between the centres of the corner cells ((b - a) * 0.5 + a), changes the configuration if the lot changed, and sets the rotation to `facing`. The orientation the toll booth picked is discarded.
    /// Otherwise computes the lot's centre and cell coverage.
    /// In the tutorial with a task, the rectangle must be the task's rectangle.
    /// The lot must fit. If there is a cost, the funds must cover it.
    /// Then demolishes the region with the placed-lot occupant filter, zones 0, zones the type (15; 11 with group 0x1508 in the preview building, 12 with group 0x1509 or with water), and creates the lot if possible.
    /// With the lot: constructs the default lot. If that fails, returns the cost to funds. If it succeeds, withdraws the cost, adds transient aura 2 at the building's position, and makes the water and subway connections.
    /// With `effects`, plays the placement effects (chosen by the larger side) and turns on the coverage effect, scaled by twice a stored value.
    pub fn place_lot(&self, pos_in: &Vector3, facing: i32, effects: bool, rect: &mut GridRect<i32>) -> bool {
        *rect = GridRect { x1: -1, y1: -1, x2: -1, y2: -1 };
        let mut cost = self.lot_cost();
        let mut ok: bool;
        if cost == -100000 {
            let mut fits = false;
            let mut result = 0i32;
            let mut msg = EngineString::new();
            if !self.can_place_lot(pos_in, facing, rect, &mut fits, &mut cost, &mut result, &mut msg) {
                return false;
            }
            self.put_lot_cost(cost);
            ok = true;
        } else {
            ok = false;
        }
        let lcm = self.lot_config_manager.borrow().clone().expect("+0x68 null");
        let Some(lc) = lcm.get_lot_configuration(self.lot_config_id.get()) else {
            return ok;
        };
        let mut pos = *pos_in;
        let fits_now: bool;
        if self.toll_booth_mode() {
            let city = ctx().city();
            let mut lot = 0u32;
            let mut f = 0i32;
            fits_now = self.pick_toll_booth_lot_and_orientation(&mut lot, &mut f, &mut pos, rect);
            let (mut ax, mut az) = (0.0f32, 0.0f32);
            city.cell_center_to_position(rect.x1, rect.y1, &mut ax, &mut az);
            let (mut bx, mut bz) = (0.0f32, 0.0f32);
            city.cell_center_to_position(rect.x2, rect.y2, &mut bx, &mut bz);
            pos.x = (bx - ax) * 0.5f32 + ax;
            pos.z = (bz - az) * 0.5f32 + az;
            if lot != self.lot_config_id.get() {
                self.change_lot_configuration(lot);
            }
            self.rotation.set(facing.cast_unsigned());
        } else {
            let (mut ox, mut oz) = (pos.x, pos.z);
            fits_now = self.get_lot_center_and_cell_coverage(facing, pos_in.x, pos_in.z, &mut ox, &mut oz, rect);
            pos.x = ox;
            pos.z = oz;
        }
        // Tutorial: only the current task's rectangle counts.
        let mut task_ok = true;
        if let Some(city) = ctx().try_city()
            && let Some(tut) = city.get_tutorial_system()
            && tut.is_tutorial()
            && let Some(task) = tut.get_current_task()
        {
            let r = task.get_region();
            if r.x1 != rect.x1 || r.y1 != rect.y1 || r.x2 != rect.x2 {
                return ok;
            }
            task_ok = r.y2 == rect.y2;
        }
        if !(fits_now && task_ok) {
            return ok;
        }
        let budget = ctx().try_budget_sim();
        let mut lot: Option<Rc<dyn LotInterface>> = None;
        let funds_ok = cost == 0 || budget.as_ref().expect("SL::spBudgetSim null").get_total_funds() >= cost;
        if funds_ok {
            let lot_mgr = ctx().try_lot_manager();
            let zone_mgr = ctx().try_zone_manager();
            let demolition = ctx().demolition();
            let water = lc.is_compatible_with_water();
            let mut region = full_region(rect);
            let filter: Rc<dyn OccupantFilterInterface> = PlaceLotOccupantFilter::default().into_rc();
            let zone_mgr = || zone_mgr.as_ref().expect("SL::spZoneManager null");
            if demolition.demolish_region(
                true,
                &region,
                Demolition_PrivilegeType(1),
                0x2000,
                false,
                Some(&filter),
                None,
                None,
                None,
                0,
                0,
            ) && zone_mgr().place_zone(&mut region, 0, true, cost == 0, true, true, false, None, None, None)
            {
                let preview = self.preview_prop.borrow().clone();
                let zone = match preview {
                    None => 15,
                    Some(p) => {
                        let occ = || p.as_occupant().expect("cISC4PropOccupant +0x18 null");
                        let g1508 = occ().is_occupant_group(OCCUPANT_GROUP_1508);
                        let g1509 = occ().is_occupant_group(OCCUPANT_GROUP_1509);
                        if g1509 || water {
                            12
                        } else if g1508 {
                            11
                        } else {
                            15
                        }
                    }
                };
                let mut region2 = full_region(rect);
                if zone_mgr().place_zone(&mut region2, zone, true, true, true, true, false, None, None, None) {
                    ok = lot_mgr.as_ref().expect("SL::spLotManager null").create_lot_if_possible(
                        rect.x1,
                        rect.y1,
                        1i32.wrapping_sub(rect.x1).wrapping_add(rect.x2),
                        1i32.wrapping_sub(rect.y1).wrapping_add(rect.y2),
                        facing,
                        &mut lot,
                        true,
                        water,
                        Some(&lc),
                    );
                }
            }
            drop(filter);
        }
        let Some(lot) = lot else {
            return ok;
        };
        let bds = ctx().building_development_sim();
        let dev = bds.get_lot_developer().expect("GetLotDeveloper null");
        let construct = lc.is_do_construction();
        ok = dev.construct_default_lot(Some(&lot), Some(&lc), self.building_type.get(), construct);
        let budget = || budget.as_ref().expect("SL::spBudgetSim null");
        if ok {
            // The original reads GetBuilding/AsOccupant/AsPropertyHolder before WithdrawFunds; the
            // getters have no side effects, so charging first is the same.
            if cost != 0 {
                budget().withdraw_funds(cost);
            }
            self.finish_placed_lot_building(&lot, rect, pos.y);
        } else {
            budget().deposit_funds(cost);
        }
        if effects {
            let mut e1: Option<Rc<dyn VisualEffectInterface>> = None;
            let mut e2: Option<Rc<dyn VisualEffectInterface>> = None;
            let dx = rect.x2.wrapping_sub(rect.x1);
            let dz = rect.y2.wrapping_sub(rect.y1);
            let m = if dx < dz { dz } else { dx };
            let em = ctx().effects_manager();
            let name = if m <= 0 {
                PLACEMENT_EFFECTS[0]
            } else if m == 1 {
                PLACEMENT_EFFECTS[1]
            } else if m < 3 {
                PLACEMENT_EFFECTS[2]
            } else {
                PLACEMENT_EFFECTS[3]
            };
            if em.create_visual_effect_by_name(name, &mut e1) {
                let e = e1.as_ref().expect("CreateVisualEffect without effect");
                e.set_source_transform(&effect_transform(1, 1, &pos, 1.0));
                e.start(VisualEffectTransitionType(0));
            }
            let cov = self.name_138.borrow().to_char().to_owned();
            if em.create_visual_effect_by_name(&cov, &mut e2) {
                self.put_coverage_effect_active(1);
                let scale = {
                    let s = f32::from_bits((self.coverage_radii() >> 32) as u32);
                    s + s
                };
                let f1 = if scale == 1.0f32 { 1 } else { 3 };
                let e = e2.as_ref().expect("CreateVisualEffect without effect");
                e.set_source_transform(&effect_transform(2, f1, &pos, scale));
                e.set_finish_notify_message(<msg::PlaceLotEffectDone as MessageId>::ID, 0);
                e.start(VisualEffectTransitionType(0));
            }
            drop(e2);
            drop(e1);
        }
        drop(lot);
        ok
    }

    /// Runs after the lot's default construction succeeds. It gets the lot's building. If there is one, it adds transient aura 2 at the building's position, and the pipe and subway connection occupants at the lot's centre cell, at height `y`. Returns whether the lot had a building.
    /// The building is checked for null instead of being used unconditionally. There is no building when the building type resolves to 0, which happens if the configuration names no known building or family, or when no building occupant lies in the lot's cells. In those cases the aura and connections are skipped, so lots such as a bus stop, park or plaza can be placed without crashing. The lot itself is left as construction leaves it.
    fn finish_placed_lot_building(&self, lot: &Rc<dyn LotInterface>, rect: &GridRect<i32>, y: f32) -> bool {
        let Some(building) = lot.get_building() else {
            return false;
        };
        let occ = building.as_occupant();
        let ph = occ.as_property_holder();
        let mut bpos = [0.0f32; 3];
        occ.get_position(&mut bpos);
        ctx().aura_sim().add_transient_effect_kind(bpos[0], bpos[2], AuraSimulator_TransientAuraEffect(2));
        let center = |rect: &GridRect<i32>| {
            let cx = rect.x1.wrapping_add((2i32.wrapping_sub(rect.x1).wrapping_add(rect.x2)) / 2).wrapping_sub(1);
            let cz = rect.y1.wrapping_add((2i32.wrapping_sub(rect.y1).wrapping_add(rect.y2)) / 2).wrapping_sub(1);
            let mut p = [0.0f32, y, 0.0f32];
            let (mut x, mut z) = (0.0f32, 0.0f32);
            ctx().city().cell_center_to_position(cx, cz, &mut x, &mut z);
            p[0] = x;
            p[2] = z;
            p
        };
        // A building occupant is always a property holder in the original (no test there either).
        if ph.expect("AsPropertyHolder null").get_property(PIPE_CONNECTION_PROPERTY).is_some() {
            let p = center(rect);
            self.insert_connection_occupant(false, &p, &occ);
        }
        let nm = ::av_lib::sl_accessor::network_manager().expect("SL::NetworkManager null");
        if nm.is_occupant_subway_station(Some(&occ)) {
            let p = center(rect);
            self.insert_connection_occupant(true, &p, &occ);
        }
        true
    }

    /// With a view, picks terrain (ignoring water) while feedback is enabled, and places the lot at the current rotation with effects.
    /// On success: sets the placed rectangle to the cell-width-scaled corners (x1, y1, x2 + 1, y2 + 1) plus the margin (2, 2, -2, -2), as integers. Sets the visual feedback to ok and hidden at the position. Stops and releases the placement effects, clears the cost indicator, clears the feedback flag, and returns true.
    /// Otherwise plays the failure sound.
    /// With a true result, decrements a counter and, if it was 1 or less, ends input.
    pub fn on_mouse_down_l(&self, x: i32, z: i32, _modifiers: u32) -> bool {
        let mut placed = false;
        let view = self.base.view3d.borrow().clone();
        if let Some(view) = view {
            let mut p = [0.0f32; 3];
            if view.pick_terrain(x, z, &mut p, false) && self.feedback_ok() != 0 {
                let pos = Vector3 { x: p[0], y: p[1], z: p[2] };
                let mut r = GridRect { x1: 0, y1: 0, x2: 0, y2: 0 };
                if self.place_lot(&pos, self.rotation.get().cast_signed(), true, &mut r) {
                    let w = ctx().terrain().cell_width();
                    let v = [r.x1, r.y1, r.x2.wrapping_add(1), r.y2.wrapping_add(1)];
                    let out: Vec<i32> =
                        (0..4).map(|i| cvttss2si(w * v[i].to_f32_lossy() + PLACED_RECT_MARGIN[i])).collect();
                    self.put_placed_rect_x1(out[0].cast_unsigned());
                    self.put_placed_rect_z1(out[1]);
                    self.put_placed_rect_x2(out[2]);
                    self.put_placed_rect_z2(out[3]);
                    self.set_visual_user_feedback(true, false, &pos);
                    self.stop_and_release(&self.effect_168);
                    self.stop_and_release(&self.effect_170);
                    view.clear_cost_indicator(true);
                    self.put_feedback_ok(0);
                    placed = true;
                }
            }
        }
        if let Some(ss) = ctx().try_ss()
            && !placed
        {
            ss_play(&*ss, PLACE_LOT_FAIL_SOUND.0, PLACE_LOT_FAIL_SOUND.1);
        }
        if placed {
            let left = self.placements_left();
            self.put_placements_left(left.wrapping_sub(1));
            if left <= 1 {
                self.base.end_input();
            }
        }
        placed
    }

    /// If the effect is running, stops it. Then clears the slot and releases the effect.
    fn stop_and_release(&self, slot: &RefCell<Option<Rc<dyn VisualEffectInterface>>>) {
        let e = slot.borrow().clone();
        if let Some(e) = e {
            if e.is_started() {
                e.stop(VisualEffectTransitionType(0));
            }
            let old = slot.borrow_mut().take();
            drop(e);
            drop(old);
        }
    }

    /// Stores the new mouse position. With no view, clears the fit flag and picks the terrain. If there is no terrain, shows the "can't place" text, clears the cost indicator and turns feedback off.
    /// With terrain: resets the rectangle to -1000 and uses the current orientation. If the 0x100 modifier bit is set, it uses the lot's centre and cell coverage. For a toll booth, it picks the toll booth lot and orientation and changes the lot configuration. Otherwise it uses the automatic orientation, which when found goes straight to the placement check and sets the orientation.
    /// If the lot fits, the placement check result is stored: a pass sets the rectangle to (0, 0, -1, -1), otherwise the orientation is set to the current one. A positive cost shows the cost indicator, otherwise it is cleared.
    /// If it does not fit, the placement check runs only through the message, the orientation is set, the cost indicator is cleared and feedback is turned off. A new message (different from the previous one) is sent to the cursor text.
    /// If the feedback, the fit state, the position (by more than 0.0001 on either axis) or the orientation changed, visual feedback is updated and all of it is written. Finally the input message queue is flushed. Returns true.
    pub fn on_mouse_move(&self, x: i32, z: i32, modifiers: u32) -> bool {
        let mut was_covered = self.feedback_ok() != 0;
        let mut fits = self.feedback_fits() != 0;
        let mut pos = self.last_position();
        let mut msg = EngineString::from_str(self.name_e0.borrow().as_str());
        self.mouse_x.set(x.cast_unsigned());
        self.put_mouse_z(z);
        let view = self.base.view3d.borrow().clone();
        if let Some(view) = view {
            self.put_feedback_fits(0);
            let mut p = [pos.x, pos.y, pos.z];
            let hit = view.pick_terrain(x, z, &mut p, false);
            pos = Vector3 { x: p[0], y: p[1], z: p[2] };
            if hit {
                let mut rect = GridRect { x1: -1000, y1: -1000, x2: -1000, y2: -1000 };
                let mut facing = self.current_facing();
                let mut result = 0i32;
                let mut cost = self.lot_cost();
                // Mirrors the original's `bl`: the coverage result, or the value read on entry.
                let mut bl = was_covered;
                let mut direct = false;
                if modifiers & 0x100 != 0 {
                    let (mut ox, mut oz) = (pos.x, pos.z);
                    bl = self.get_lot_center_and_cell_coverage(facing, pos.x, pos.z, &mut ox, &mut oz, &mut rect);
                    pos.x = ox;
                    pos.z = oz;
                } else if !self.toll_booth_mode() {
                    let lcm = self.lot_config_manager.borrow().clone().expect("+0x68 null");
                    if let Some(lc) = lcm.get_lot_configuration(self.lot_config_id.get())
                        && self.get_automatic_facing_and_cell_coverage(&lc, &mut pos, &mut facing, &mut rect)
                    {
                        self.rotation.set(facing.cast_unsigned());
                        direct = true;
                    }
                } else {
                    let mut lot = 0u32;
                    bl = self.pick_toll_booth_lot_and_orientation(&mut lot, &mut facing, &mut pos, &mut rect);
                    if lot != self.lot_config_id.get() {
                        self.change_lot_configuration(lot);
                    }
                    self.rotation.set(facing.cast_unsigned());
                }
                if bl || direct {
                    let passed =
                        self.can_place_lot(&pos, facing, &mut rect, &mut fits, &mut cost, &mut result, &mut msg);
                    self.put_lot_cost(cost);
                    if passed {
                        self.put_placed_rect_x1(0);
                        self.put_placed_rect_z1(0);
                        self.put_placed_rect_x2(-1);
                        self.put_placed_rect_z2(-1);
                    } else {
                        self.rotation.set(self.current_facing().cast_unsigned());
                    }
                    let c = self.lot_cost();
                    if c > 0 {
                        // SetCostIndicator takes the `long long` in rsi; the trait is u32.
                        view.set_cost_indicator(c.trunc::<u32>());
                    } else {
                        view.clear_cost_indicator(false);
                    }
                    was_covered = passed;
                } else {
                    self.can_place_lot(&pos, facing, &mut rect, &mut fits, &mut cost, &mut result, &mut msg);
                    self.put_lot_cost(cost);
                    self.rotation.set(facing.cast_unsigned());
                    view.clear_cost_indicator(false);
                    was_covered = false;
                }
            } else {
                fits = false;
                let s = ::av_lib::sl_string::SLString::from_ids(CAN_PLACE_LOT_TEXT_GROUP, CAN_PLACE_LOT_TEXT[0], true);
                msg = EngineString::from_str(s.string.as_str());
                was_covered = false;
                view.clear_cost_indicator(false);
            }
        }
        if self.name_e0.borrow().as_str().as_bytes() != msg.as_str().as_bytes() {
            *self.name_e0.borrow_mut() = EngineString::from_str(msg.as_str());
            let view = self.base.view3d.borrow().clone().expect("+0x28 null");
            let text = self.name_e0.borrow();
            view.set_cursor_text(PLACE_LOT_CURSOR_TEXT, 0, None, Some(&text), View3DWin_CursorTextIcon(1));
        }
        let old = self.last_position();
        let near = |a: f32, b: f32| (a - b).abs() < MOVE_EPSILON;
        let same = (self.feedback_ok() != 0) == was_covered
            && (self.feedback_fits() != 0) == fits
            && near(old.x, pos.x)
            && near(old.y, pos.y)
            && near(old.z, pos.z)
            && self.last_facing() == self.current_facing();
        if !same {
            self.set_visual_user_feedback(was_covered, fits, &pos);
            self.put_feedback_ok(u8::from(was_covered));
            self.put_feedback_fits(u8::from(fits));
            self.put_last_position(pos);
            self.put_last_facing(self.current_facing());
        }
        self.flush_wm_input();
        true
    }

    /// Clears the fit flag, updates visual feedback with the cleared state, removes the pending message, and clears the cursor text and cost indicator. Returns true.
    pub fn on_mouse_exit(&self) -> bool {
        self.put_feedback_fits(0);
        self.set_visual_user_feedback(self.feedback_ok() != 0, false, &self.last_position());
        *self.name_e0.borrow_mut() = EngineString::new();
        let view = self.base.view3d.borrow().clone().expect("+0x28 null");
        view.clear_cursor_text(PLACE_LOT_CURSOR_TEXT);
        view.clear_cost_indicator(false);
        true
    }

    /// Always returns false.
    /// Without an active coverage effect, the two related messages recalculate coverage through the view's helper. One message clears the coverage effect and recalculates. Another shows the grid helper when the terrain view does not display the grid. The last two stop and release the two pending effects and update visual feedback. Coverage is recalculated only when a view exists.
    pub fn do_message(&self, msg: &framework::message2::MessageRef) -> bool {
        msg::match_msg!(msg {
            msg::OccupantInserted(_) | msg::OccupantRemoved(_) => {
                if self.coverage_effect_active() != 0 {
                    return false;
                }
            }
            msg::PlaceLotEffectDone(_) => self.put_coverage_effect_active(0),
            msg::ZoneNotification(_) => {
                let tv = ctx().terrain().get_view().expect("GetView null");
                self.grid_helper.show_effect(!tv.get_display_grid_flag());
                return false;
            }
            msg::ViewChanged(_) | msg::EffectsParsed(_) => {
                self.stop_and_release(&self.effect_168);
                self.stop_and_release(&self.effect_170);
                self.set_visual_user_feedback(
                    self.feedback_ok() != 0,
                    self.feedback_fits() != 0,
                    &self.last_position(),
                );
                return false;
            }
            _ => return false,
        });
        let view = self.base.view3d.borrow().clone();
        if let Some(view) = view {
            view.get_coverage_helper().expect("GetCoverageHelper").recalc_coverage();
        }
        false
    }
}

impl Drop for ViewInputControlPlaceLot {
    /// Drop frees the props vector without releasing its references; this leak is kept on purpose, via `mem::forget`. Then the texture, the vectors and the remaining handles are released in order. The other fields are dropped automatically, and the base releases nothing.
    fn drop(&mut self) {
        for p in std::mem::take(self.preview_props.get_mut()) {
            std::mem::forget(p.prop);
        }
        drop(self.texture_binding.get_mut().take());
        // ~__vector_base releases from the end to the start.
        while let Some(e) = self.effects_198.get_mut().pop() {
            drop(e);
        }
        while let Some(e) = self.effects_180.get_mut().pop() {
            drop(e);
        }
        drop(self.preview_prop.get_mut().take());
        drop(self.effect_170.get_mut().take());
        drop(self.effect_168.get_mut().take());
        drop(self.effect_160.get_mut().take());
    }
}

#[allow(clippy::all)]
#[cfg(test)]
mod tests_lot_center_and_networks;

// ---------------------------------------------------------------------------------------------
// LotConfigurationFilterMonopoly e LotConfigurationFilterByBuildingType (sheet R-O0-11)
// ---------------------------------------------------------------------------------------------

/// Property ID of the 'monopoly' exemplar property that the filter looks for on the lot's buildings.
pub const MONOPOLY_PROPERTY_ID: u32 = 0x2781_283f;
/// Interface ID of the exemplar resource interface, used by the filter's resource lookup.
pub const IID_RES_EXEMPLAR: u32 = 0xa521_60f5;

/// Helper that reads a boolean property value from a property holder.
fn monopoly_prop_bool(h: &dyn PropertyHolderInterface, id: u32) -> Option<bool> {
    let p = h.get_property(id)?;
    let mut out = false;
    (p.get_property_value().get_val_bool(&mut out) & 0xff != 0).then_some(out)
}

/// Monopoly lot filter. It holds the control reference, the lot configuration manager, the resource manager and the building development simulator, all without adding a reference.
pub struct LotConfigurationFilterMonopoly {
    pub base: ::av_sim::lot_configuration_filter::LotConfigurationFilter,
    pub include_all: bool,
    pub lot_configuration_manager: Option<Rc<dyn LotConfigurationManagerInterface>>,
    pub building_development_sim: Option<Rc<dyn BuildingDevelopmentSimulatorInterface>>,
}

impl LotConfigurationFilterMonopoly {
    /// Constructs the filter, reading the global services at construction time.
    pub fn new(f10: bool) -> Rc<Self> {
        Rc::new(Self {
            base: ::av_sim::lot_configuration_filter::LotConfigurationFilter {
                ref_count: framework::refcount::RefCount::new(0),
            },
            include_all: f10,
            lot_configuration_manager: ctx().try_lot_configuration_manager(),
            building_development_sim: ctx().try_building_development_sim(),
        })
    }
}

// The destructor only runs the base destructor. The held pointers carry no reference, so nothing is released.

impl Object for LotConfigurationFilterMonopoly {
    // The interface lookup: LotConfigurationFilterInterface and Object (1) give `this` with AddRef.
    framework::interfaces! { LotConfigurationFilterMonopoly {
        dyn LotConfigurationFilterInterface,
        dyn Object,
    } }
}

impl LotConfigurationFilterInterface for LotConfigurationFilterMonopoly {
    /// If the filter's control reference is missing, or the configuration has no building object, returns true.
    /// Otherwise checks each building ID of the object. For each one, the building key is looked up (zeroed beforehand), the exemplar resource is fetched from the resource manager, and the monopoly property is read as a bool (reset to false for each ID). The first true result makes this return false. The resource manager is the shared global, the same as the held field.
    fn is_lot_configuration_included(&self, cfg: Option<&Rc<dyn LotConfigurationInterface>>) -> bool {
        if self.include_all {
            return true;
        }
        let cfg = cfg.expect("cISC4LotConfiguration null (the original does not test)");
        let Some(obj) = cfg.get_primary_building_configuration_object() else { return true };
        let mut ids: Vec<u32> = Vec::new();
        let lcm = self.lot_configuration_manager.clone().expect("+0x18 (the original does not test)");
        lcm.get_object_id_array(Some(&obj), &mut ids);
        let n = ids.len().trunc::<i32>();
        let bds = self.building_development_sim.clone().expect("+0x28 (the original does not test)");
        for &id in ids.iter().take(n.max(0).wrap::<usize>()) {
            let mut key = PersistResourceKey { type_id: 0, group_id: 0, instance_id: 0 };
            let mut flag = false;
            if bds.get_building_key_from_type(id, &mut key) {
                let rm = ::av_res::exemplar_cache::sp_rm_slots().expect("+0x20 spRM (the original does not test)");
                if let Some(ex) =
                    rm.get_resource(&key, IID_RES_EXEMPLAR).and_then(|a| a.role::<dyn ResExemplarInterface>())
                {
                    let h = ex.as_isc_property_holder().expect("AsISCPropertyHolder (the original does not test)");
                    flag = monopoly_prop_bool(&*h, MONOPOLY_PROPERTY_ID).unwrap_or(flag);
                }
            }
            if flag {
                return false;
            }
        }
        true
    }
}

/// Filter by building type. It stores the building type and holds the lot configuration manager without adding a reference.
pub struct LotConfigurationFilterByBuildingType {
    pub base: ::av_sim::lot_configuration_filter::LotConfigurationFilter,
    pub building_type: u32,
    pub lot_configuration_manager: Option<Rc<dyn LotConfigurationManagerInterface>>,
}

impl LotConfigurationFilterByBuildingType {
    /// Constructs the filter with the given building type.
    pub fn new(building_type: u32) -> Rc<Self> {
        Rc::new(Self {
            base: ::av_sim::lot_configuration_filter::LotConfigurationFilter {
                ref_count: framework::refcount::RefCount::new(0),
            },
            building_type,
            lot_configuration_manager: ctx().try_lot_configuration_manager(),
        })
    }
}

// The destructor only runs the base destructor.

impl Object for LotConfigurationFilterByBuildingType {
    // The interface lookup: LotConfigurationFilterInterface and Object (1) give `this` with AddRef.
    framework::interfaces! { LotConfigurationFilterByBuildingType {
        dyn LotConfigurationFilterInterface,
        dyn Object,
    } }
}

impl LotConfigurationFilterInterface for LotConfigurationFilterByBuildingType {
    /// Delegates to the lot configuration helper, checking whether the configuration has this filter's building type.
    fn is_lot_configuration_included(&self, cfg: Option<&Rc<dyn LotConfigurationInterface>>) -> bool {
        let lcm = self.lot_configuration_manager.clone().expect("+0x10 (the original does not test)");
        lcm.lot_configuration_has_building_type(cfg, self.building_type, None)
    }
}

#[allow(clippy::all)]
#[cfg(test)]
mod tests_place_lot_building;

// P-tools: the tool built as a COM-style object with its message target `target`.
impl ViewInputControlPlaceLot {
    /// `new` in an Rc, with `target` (the message target subobject) pointing back
    /// at it weakly: what the view's control construction gives.
    pub fn new_rc(building_mode: i32, lot_config_id: u32, building_type: u32, monopoly: bool) -> Rc<Self> {
        let rc = Rc::new(Self::new(building_mode, lot_config_id, building_type, monopoly));
        let t = crate::view_input_control_zone::weak_control_target(&rc, ViewInputControlPlaceLot::do_message);
        *rc.target.borrow_mut() = Some(t);
        rc
    }
}

/// The control as seen by the lower crates: the tool layer builds it for the place-lot command.
impl ::av_iface::ViewInputControlPlaceLotInj for ViewInputControlPlaceLot {
    /// Places a lot at the given position and rotation.
    fn place_lot(&self, position: &Vector3, rotation: i32, check_only: bool, rect: &mut GridRect<i32>) -> bool {
        ViewInputControlPlaceLot::place_lot(self, position, rotation, check_only, rect)
    }
}

/// Creates a new place-lot control for the lower crates, passing the integer, two unsigned and boolean arguments through to the constructor.
pub fn new_place_lot_inj(
    building_mode: i32,
    lot_config_id: u32,
    building_type: u32,
    monopoly: bool,
) -> Rc<dyn ::av_iface::ViewInputControlPlaceLotInj> {
    ViewInputControlPlaceLot::new_rc(building_mode, lot_config_id, building_type, monopoly)
}

// ---- P-tools: the tool as a COM object (ViewInputControlInterface vtable) ----

impl ::av_iface::Object for ViewInputControlPlaceLot {
    // Answers interface queries: the base interface, the view-input-control interface and the unknown interface all return this object.
    crate::com_macros::view_input_control_faces!(ViewInputControlPlaceLot);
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

/// ViewInputControlInterface of `ViewInputControlPlaceLot`: the class's own overrides, the rest from ViewInputControl.
impl ::av_iface::ViewInputControlInterface for ViewInputControlPlaceLot {
    fn init(&self) -> bool {
        ViewInputControlPlaceLot::init(self)
    }
    fn shutdown(&self) -> bool {
        ViewInputControlPlaceLot::shutdown(self)
    }
    fn get_id(&self) -> u32 {
        ::av_iface::ViewInputControlInterface::get_id(&self.base)
    }
    fn set_id(&self, new_id: u32) {
        ::av_iface::ViewInputControlInterface::set_id(&self.base, new_id);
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
    fn set_window(&self, window: Option<&::std::rc::Rc<dyn ::av_iface::WinInterface>>) {
        ::av_iface::ViewInputControlInterface::set_window(&self.base, window);
    }
    fn is_self_scrolling_view(&self) -> bool {
        ::av_iface::ViewInputControlInterface::is_self_scrolling_view(&self.base)
    }
    fn should_stack(&self) -> bool {
        ::av_iface::ViewInputControlInterface::should_stack(&self.base)
    }
    fn on_character(&self, character: i8) -> bool {
        ::av_iface::ViewInputControlInterface::on_character(&self.base, character)
    }
    fn on_key_down(&self, vkey: u32, modifiers: u32) -> bool {
        ViewInputControlPlaceLot::on_key_down(self, vkey, modifiers)
    }
    fn on_key_up(&self, vkey: u32, modifiers: u32) -> bool {
        ::av_iface::ViewInputControlInterface::on_key_up(&self.base, vkey, modifiers)
    }
    fn on_mouse_down_l(&self, x: i32, y: i32, modifiers: u32) -> bool {
        ViewInputControlPlaceLot::on_mouse_down_l(self, x, y, modifiers)
    }
    fn on_mouse_down_r(&self, x: i32, y: i32, modifiers: u32) -> bool {
        ::av_iface::ViewInputControlInterface::on_mouse_down_r(&self.base, x, y, modifiers)
    }
    fn on_mouse_up_l(&self, x: i32, y: i32, modifiers: u32) -> bool {
        ::av_iface::ViewInputControlInterface::on_mouse_up_l(&self.base, x, y, modifiers)
    }
    fn on_mouse_up_r(&self, x: i32, y: i32, modifiers: u32) -> bool {
        ::av_iface::ViewInputControlInterface::on_mouse_up_r(&self.base, x, y, modifiers)
    }
    fn on_mouse_move(&self, x: i32, y: i32, modifiers: u32) -> bool {
        ViewInputControlPlaceLot::on_mouse_move(self, x, y, modifiers)
    }
    fn on_mouse_wheel(&self, x: i32, y: i32, modifiers: u32, wheel_delta: i32) -> bool {
        ::av_iface::ViewInputControlInterface::on_mouse_wheel(&self.base, x, y, modifiers, wheel_delta)
    }
    fn on_mouse_exit(&self) -> bool {
        ViewInputControlPlaceLot::on_mouse_exit(self)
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

#[cfg(test)]
mod tests_pick_dialogs;

#[cfg(test)]
mod tests_b0260 {
    use super::*;

    /// Toll booth lot configuration table for network types; element 2 (offset 0x8) is 0x8bf9b356.
    #[test]
    fn toll_booth_lot_config_for_network_type_is_the_cited_table() {
        assert_eq!(TOLL_BOOTH_LOT_CONFIG_FOR_NETWORK_TYPE[0], TOLL_BOOTH_LOT_CONFIG);
        assert_eq!(TOLL_BOOTH_LOT_CONFIG_FOR_NETWORK_TYPE[2], 0x8bf9_b356);
        // Same lot as the toll booth control's own table, which the test fixtures cover.
        assert_eq!(
            TOLL_BOOTH_LOT_CONFIG_FOR_NETWORK_TYPE[2],
            crate::view_input_control_toll_booth::LOT_CONFIG_FOR_NETWORK_TYPE[2]
        );
    }
}

#[cfg(test)]
mod tests_lot_facing_rule;

#[cfg(test)]
mod tests_libm {
    use super::*;

    /// The placement feedback's rotation takes the `x86_64` libm's `sincosf`, bit for bit, at the eight angles the
    /// four rotations give and at any other angle a rotation property may hold: the arm64 `sin_cos` agrees at the
    /// eight but misses by one ulp elsewhere.
    #[test]
    fn the_rotation_takes_the_x86_sincosf() {
        let check = |a: f32| {
            let (s, c) = sincosf_x86(a);
            let (xs, xc) = framework::x86_libm::sincosf(a);
            assert_eq!((s.to_bits(), c.to_bits()), (xs.to_bits(), xc.to_bits()), "sincosf({a})");
        };
        for rotation in 0..4i32 {
            check(rotation.to_f32_lossy() * f32::from_bits(0x4049_0fd0) * 0.5);
            check((f64::from(rotation) * -3.14159f64 * 0.5f64).to_f32_lossy());
        }
        let (s, _) = sincosf_x86(-10.034229);
        assert_eq!(s.to_bits(), 0x3f12_89f7_u32, "sinf(-10.034229)");
        for rotation in 4..1000i32 {
            check(rotation.to_f32_lossy() * f32::from_bits(0x4049_0fd0) * 0.5);
            check(rotation.to_f32_lossy() * 0.01);
        }
    }
}

#[cfg(test)]
mod state_tests {
    use super::*;

    #[test]
    fn state_is_send_and_sync() {
        fn ok<T: Send + Sync>() {}
        ok::<PlaceLotState>();
    }

    #[test]
    fn constructor_defaults_and_round_trips() {
        let s = ViewInputControlPlaceLot::new(3, 0x10, 0x20, false);
        assert_eq!(s.building_mode(), 3);
        s.put_building_mode(s.building_mode() + 1);
        assert_eq!(s.building_mode(), 4);
        s.put_mouse_z(s.mouse_z() - 2);
        assert_eq!(s.mouse_z(), -2);
    }
}

#[cfg(test)]
mod tests_giant_replay_skip_ui {
    use super::*;

    /// A view manager recording the data views pushed and popped.
    #[derive(Default)]
    struct Views(RefCell<Vec<String>>);
    impl Object for Views {}
    impl FakeViewManager for Views {
        fn push_view(&self, view: u32) {
            self.0.borrow_mut().push(format!("push {view}"));
        }
        fn pop_view(&self, view: u32) {
            self.0.borrow_mut().push(format!("pop {view}"));
        }
    }

    /// An effects manager recording the effects asked for by name, and making none.
    #[derive(Default)]
    struct Effects(RefCell<Vec<String>>);
    impl Object for Effects {}
    impl FakeEffectsManagerInterface for Effects {
        fn create_visual_effect_by_name(&self, name: &str, _out: &mut Option<Rc<dyn VisualEffectInterface>>) -> bool {
            self.0.borrow_mut().push(name.to_owned());
            false
        }
    }

    /// The prop of the lot configuration's one prop object.
    const PROP: u32 = 0x1234_5678;

    /// A lot configuration of 2 x 2 cells holding one prop.
    struct Lot;
    impl Object for Lot {}
    impl FakeLotConfigurationInterface for Lot {
        fn get_size(&self, x: &mut u32, z: &mut u32) {
            (*x, *z) = (2, 2);
        }
        fn get_lot_configuration_object_array(&self) -> Rc<Vec<Rc<LotConfigObject>>> {
            Rc::new(vec![Rc::new(LotConfigObject { kind: 1, ids: vec![PROP], ..LotConfigObject::default() })])
        }
    }

    /// A lot configuration manager holding [`Lot`] under every id.
    struct Lots;
    impl Object for Lots {}
    impl FakeLotConfigurationManagerInterface for Lots {
        fn get_lot_configuration(&self, _id: u32) -> Option<Rc<dyn LotConfigurationInterface>> {
            Some(Rc::new(Lot))
        }
    }

    /// A prop manager recording the prop types asked about, knowing none.
    #[derive(Default)]
    struct Props(RefCell<Vec<u32>>);
    impl Object for Props {}
    impl FakePropManagerInterface for Props {
        fn is_prop_type_valid(&self, prop_type: u32) -> bool {
            self.0.borrow_mut().push(prop_type);
            false
        }
    }

    /// A terrain of 16 m cells.
    struct Terrain;
    impl Object for Terrain {}
    impl FakeTerrainMapInterface for Terrain {
        fn cell_width(&self) -> f32 {
            16.0
        }
    }
    impl FakeTerrainInterface for Terrain {}

    /// The preview building, made already.
    struct Preview;
    impl Object for Preview {}
    impl FakePropOccupantInterface for Preview {}

    /// A tool whose lot shows data view `view_id` while it is held.
    fn tool_with_data_view(view_id: i32) -> ViewInputControlPlaceLot {
        let t = ViewInputControlPlaceLot::new(0, 1, 0, false);
        t.put_view_id(view_id);
        t
    }

    /// Behaviour: the giant city replay switch is on only inside [`with_giant_replay_skip_ui`], nested replays
    /// included, and goes off again when the replay inside it panics.
    /// Why: the switch is per thread and outlives the replay; left on, every lot the player places in the next city
    /// would lose the data view, the cursor and the preview the original shows.
    #[test]
    fn the_switch_is_on_only_inside_the_replay_and_off_after_a_panic() {
        let _mode = framework::clock::deterministic_on_this_thread(false);
        assert!(!giant_replay_skip_ui(), "off outside a replay");
        assert!(with_giant_replay_skip_ui(giant_replay_skip_ui), "on inside a replay");
        assert!(with_giant_replay_skip_ui(|| with_giant_replay_skip_ui(|| 1) == 1 && giant_replay_skip_ui()));
        assert!(!giant_replay_skip_ui(), "off after a replay");
        let unwound = std::panic::catch_unwind(|| with_giant_replay_skip_ui(|| panic!("a replay that panics")));
        assert!(unwound.is_err());
        assert!(!giant_replay_skip_ui(), "off after a replay that panicked");
    }

    /// Behaviour: in a deterministic run the switch stays off, even inside [`with_giant_replay_skip_ui`].
    /// Why: deterministic runs must do exactly what the original does, which shows every placed lot's data view.
    #[test]
    fn the_switch_is_never_on_in_deterministic_runs() {
        let _mode = framework::clock::deterministic_on_this_thread(true);
        assert!(!with_giant_replay_skip_ui(giant_replay_skip_ui));
    }

    /// Behaviour: a tool whose lot has a data view pushes it when it starts and pops it when it shuts down; a lot
    /// with none never asks for the view manager.
    /// Why: this is what the original does for a lot of the 0x1401 or 0x1302 occupant groups (views 10 and 242), and
    /// the replay switch must leave it as it was.
    #[test]
    fn a_held_tool_pushes_its_data_view_and_pops_it() {
        let _mode = framework::clock::deterministic_on_this_thread(false);
        let views = Rc::new(Views::default());
        let vm = || Some(views.clone() as Rc<dyn ViewManager>);
        let t = tool_with_data_view(242);
        t.push_data_view(vm);
        t.pop_data_view(vm);
        assert_eq!(*views.0.borrow(), ["push 242", "pop 242"]);
        let none = tool_with_data_view(0);
        none.push_data_view(|| unreachable!("a lot without a data view pushes none"));
        none.pop_data_view(|| unreachable!("a lot without a data view pops none"));
    }

    /// Behaviour: a placement in a giant city replay neither pushes nor pops its lot's data view, even when the
    /// replay ends between the two; the next tool pushes and pops it again, and a deterministic run always does.
    /// Why: pushing and popping a data view filters every occupant of the city again; a converted 1024 x 768 city
    /// with 200,000 occupants did that twice per replayed lot, and nothing draws a replayed placement. Popping a view
    /// the tool never pushed would take off the stack a view of the same id another tool pushed.
    #[test]
    fn a_replayed_placement_neither_pushes_nor_pops_its_data_view() {
        let _mode = framework::clock::deterministic_on_this_thread(false);
        let views = Rc::new(Views::default());
        let vm = || Some(views.clone() as Rc<dyn ViewManager>);
        let t = tool_with_data_view(242);
        with_giant_replay_skip_ui(|| {
            t.push_data_view(vm);
            t.pop_data_view(vm);
        });
        assert!(views.0.borrow().is_empty(), "the replay pushes and pops nothing: {:?}", views.0.borrow());
        with_giant_replay_skip_ui(|| t.push_data_view(vm));
        t.pop_data_view(vm);
        assert!(views.0.borrow().is_empty(), "a tool started in the replay pops nothing after it");
        t.push_data_view(vm);
        t.pop_data_view(vm);
        assert_eq!(*views.0.borrow(), ["push 242", "pop 242"], "the next tool shows its data view again");
        let _mode = framework::clock::deterministic_on_this_thread(true);
        with_giant_replay_skip_ui(|| {
            t.push_data_view(vm);
            t.pop_data_view(vm);
        });
        assert_eq!(*views.0.borrow(), ["push 242", "pop 242", "push 242", "pop 242"], "deterministic");
    }

    /// Behaviour: a tool makes its cursor's effects, the local grid and the lot's inactive plop effect; a placement
    /// in a giant city replay makes none.
    /// Why: the effects follow the cursor over the city, and nothing draws a replayed placement.
    #[test]
    fn a_replayed_placement_makes_no_cursor_effects() {
        let _mode = framework::clock::deterministic_on_this_thread(false);
        let effects = Rc::new(Effects::default());
        ctx().set_effects_manager(Some(effects.clone()));
        let t = ViewInputControlPlaceLot::new(0, 1, 0, false);
        t.set_plop_effect_names("PlopMode_Police_Plop", "PlopMode_Police_Inactive");
        with_giant_replay_skip_ui(|| t.create_cursor_effects());
        assert!(effects.0.borrow().is_empty(), "the replay makes no effect: {:?}", effects.0.borrow());
        t.create_cursor_effects();
        assert_eq!(*effects.0.borrow(), ["local_grid", "PlopMode_Police_Inactive"]);
    }

    /// Behaviour: in a giant city replay the building preview keeps its preview building, but makes no preview prop
    /// for the lot's props and no footprint texture (this test has no graphics system to make one with).
    /// Why: placing the lot reads its zone type from the preview building's occupant groups, and its demolition
    /// privilege from the data view the preview building sets, so both stay as the original makes them; the props
    /// and the texture are only drawn under the cursor, and nothing draws a replayed placement.
    #[test]
    fn a_replayed_placement_keeps_the_preview_building_and_makes_no_cursor_preview() {
        let _mode = framework::clock::deterministic_on_this_thread(false);
        let props = Rc::new(Props::default());
        ctx().set_prop_manager(Some(props.clone()));
        ctx().set_terrain(Some(Rc::new(Terrain)));
        let t = ViewInputControlPlaceLot::new(0, 1, 0, false);
        *t.lot_config_manager.borrow_mut() = Some(Rc::new(Lots));
        *t.preview_prop.borrow_mut() = Some(Rc::new(Preview));
        with_giant_replay_skip_ui(|| t.get_building_preview_model());
        assert!(t.preview_prop.borrow().is_some(), "the preview building stays");
        assert!(props.0.borrow().is_empty(), "no preview prop is asked for: {:?}", props.0.borrow());
        assert!(t.preview_props.borrow().is_empty());
        assert!(t.texture_binding.borrow().is_none(), "no footprint texture");
    }
}
