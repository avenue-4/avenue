//! Shared fakes of the occupant layer: [`FakeOccupant`], [`FakePropertyHolder`] and
//! [`FakeOccupantManager`]. Stored inputs and recorded calls only, no behaviour of the original:
//! a test seeds the occupants the original would find in the city and reads what the code under
//! test did to them.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use av_api::*;
use framework::Object;
use framework::cast::*;

/// A stored property value, read back through the VariantInterface getters.
#[derive(Clone, Debug, PartialEq)]
pub enum FakeValue {
    Bool(bool),
    Uint8(u8),
    Uint32(u32),
    Sint32(i32),
    Sint64(i64),
    Float32(f32),
    /// A multi-value uint32 property (`GetCount` and `RefUint32`).
    Uint32s(Vec<u32>),
}

impl FakeValue {
    /// The value as a number, for the numeric getters (the first entry of a list).
    fn number(&self) -> f64 {
        match self {
            FakeValue::Bool(b) => f64::from(u8::from(*b)),
            FakeValue::Uint8(v) => f64::from(*v),
            FakeValue::Uint32(v) => f64::from(*v),
            FakeValue::Sint32(v) => f64::from(*v),
            FakeValue::Sint64(v) => (*v).to_f64_lossy(),
            FakeValue::Float32(v) => f64::from(*v),
            FakeValue::Uint32s(v) => f64::from(v.first().copied().unwrap_or(0)),
        }
    }
}

/// A VariantInterface over one [`FakeValue`]: every numeric getter answers it converted and 1; the
/// setters the code under test reaches store the new value.
pub struct FakeVariant {
    pub value: RefCell<FakeValue>,
}

impl Object for FakeVariant {}

impl FakeVariantInterface for FakeVariant {
    fn get_type(&self) -> u32 {
        // The variant type ids: scalars 1..=10, and an array sets 0x8000 on its element id.
        match &*self.value.borrow() {
            FakeValue::Bool(_) => 1,
            FakeValue::Uint8(_) => 2,
            FakeValue::Uint32(_) => 6,
            FakeValue::Sint32(_) => 7,
            FakeValue::Sint64(_) => 9,
            FakeValue::Float32(_) => 10,
            FakeValue::Uint32s(_) => 0x8006,
        }
    }
    fn get_count(&self) -> u32 {
        match &*self.value.borrow() {
            FakeValue::Uint32s(v) => v.len().trunc::<u32>(),
            _ => 1,
        }
    }
    fn get_val_bool(&self, out: &mut bool) -> u32 {
        *out = self.value.borrow().number() != 0.0;
        1
    }
    fn get_val_bool_2(&self) -> bool {
        self.value.borrow().number() != 0.0
    }
    fn as_bool(&self) -> *mut bool {
        match &mut *self.value.borrow_mut() {
            FakeValue::Bool(v) => std::ptr::from_mut(v),
            _ => std::ptr::null_mut(),
        }
    }
    fn as_bool_2(&self) -> bool {
        self.value.borrow().number() != 0.0
    }
    fn set_val_bool(&self, value: bool) -> u32 {
        *self.value.borrow_mut() = FakeValue::Bool(value);
        1
    }
    fn get_val_uint8(&self, out: &mut u8) -> u32 {
        *out = self.value.borrow().number().trunc_sat::<u8>();
        1
    }
    fn get_val_uint32(&self, out: &mut u32) -> u32 {
        *out = self.value.borrow().number().trunc_sat::<u32>();
        1
    }
    fn get_val_uint32_2(&self) -> u32 {
        self.value.borrow().number().trunc_sat::<u32>()
    }
    fn get_val_sint32(&self, out: &mut i32) -> u32 {
        *out = self.value.borrow().number().trunc_sat::<i32>();
        1
    }
    fn get_val_sint64(&self, out: &mut i64) -> u32 {
        *out = self.value.borrow().number().trunc_sat::<i64>();
        1
    }
    fn get_val_float32(&self, out: &mut f32) -> u32 {
        *out = self.value.borrow().number().to_f32_lossy();
        1
    }
    fn get_val_float32_2(&self) -> f32 {
        self.value.borrow().number().to_f32_lossy()
    }
    fn set_val_uint32(&self, value: u32) -> u32 {
        *self.value.borrow_mut() = FakeValue::Uint32(value);
        1
    }
    fn set_val_sint64(&self, value: i64) -> u32 {
        *self.value.borrow_mut() = FakeValue::Sint64(value);
        1
    }
    fn ref_uint32(&self) -> *mut u32 {
        match &mut *self.value.borrow_mut() {
            FakeValue::Uint32s(v) => v.as_mut_ptr(),
            _ => std::ptr::null_mut(),
        }
    }
}

/// A cISCProperty: its ID and one [`FakeVariant`].
pub struct FakeProperty {
    pub id: u32,
    pub value: Rc<FakeVariant>,
}

impl Object for FakeProperty {}

impl FakePropertyInterface for FakeProperty {
    fn get_property_id(&self) -> u32 {
        self.id
    }
    fn get_property_value(&self) -> Rc<dyn VariantInterface> {
        self.value.clone()
    }
    fn get_property_value_mut(&self) -> Rc<dyn VariantInterface> {
        self.value.clone()
    }
}

/// A cISCPropertyHolder that keeps the properties it is given (seeded by the test or added by
/// the code under test, e.g. `cSCPropertyHelp::SetPropertyValue`'s `AddProperty`).
#[derive(Default)]
pub struct FakePropertyHolder {
    pub props: RefCell<Vec<Rc<dyn PropertyInterface>>>,
}

impl FakePropertyHolder {
    /// Stores `v` under `id` (replacing an earlier one).
    pub fn set(&self, id: u32, v: FakeValue) {
        let p: Rc<dyn PropertyInterface> =
            Rc::new(FakeProperty { id, value: Rc::new(FakeVariant { value: RefCell::new(v) }) });
        PropertyHolderInterface::add_property(self, Some(&p), true);
    }

    /// The value under `id` as a number (bools 0/1), None without the property.
    pub fn number(&self, id: u32) -> Option<f64> {
        let p = PropertyHolderInterface::get_property(self, id)?;
        let mut v = 0f32;
        let mut b = false;
        let val = p.get_property_value();
        // a bool reads exactly through GetValBool; anything else through the float getter
        if val.get_val_float32(&mut v) != 0 {
            return Some(f64::from(v));
        }
        val.get_val_bool(&mut b);
        Some(f64::from(u8::from(b)))
    }
}

impl Object for FakePropertyHolder {}

impl FakePropertyHolderInterface for FakePropertyHolder {
    fn has_property(&self, id: u32) -> bool {
        PropertyHolderInterface::get_property(self, id).is_some()
    }
    fn get_property(&self, id: u32) -> Option<Rc<dyn PropertyInterface>> {
        self.props.borrow().iter().find(|p| p.get_property_id() == id).cloned()
    }
    fn add_property(&self, prop: Option<&Rc<dyn PropertyInterface>>, _a1: bool) {
        let Some(p) = prop else { return };
        let id = p.get_property_id();
        let mut v = self.props.borrow_mut();
        v.retain(|q| q.get_property_id() != id);
        v.push(p.clone());
    }
    fn remove_property(&self, id: u32, _a1: bool) -> bool {
        let mut v = self.props.borrow_mut();
        let n = v.len();
        v.retain(|q| q.get_property_id() != id);
        v.len() != n
    }
}

/// An OccupantInterface with a stored type, position, box, city cells, flags and properties. It
/// records the removal flags the code under test sets.
pub struct FakeOccupant {
    pub ty: u32,
    pub position: Cell<[f32; 3]>,
    pub bbox: Cell<([f32; 3], [f32; 3])>,
    pub cells: Cell<GridRect<i32>>,
    pub flags: Cell<u32>,
    pub removal_flags: Cell<i32>,
    pub holder: Rc<FakePropertyHolder>,
    /// The occupant groups `IsOccupantGroup` answers true for (none by default).
    pub groups: RefCell<Vec<u32>>,
}

impl FakeOccupant {
    /// An occupant of type `ty` on the city cell (x, z) of 16 m: its position is the cell centre, its box the cell 16 m high, and the in-city flag (1) set.
    pub fn at_cell(ty: u32, x: i32, z: i32) -> Rc<FakeOccupant> {
        let (px, pz) = (x.to_f32_lossy() * 16.0 + 8.0, z.to_f32_lossy() * 16.0 + 8.0);
        Rc::new(FakeOccupant {
            ty,
            position: Cell::new([px, 0.0, pz]),
            bbox: Cell::new(([px - 8.0, 0.0, pz - 8.0], [px + 8.0, 16.0, pz + 8.0])),
            cells: Cell::new(GridRect { x1: x, y1: z, x2: x, y2: z }),
            flags: Cell::new(1),
            removal_flags: Cell::new(0),
            holder: Rc::new(FakePropertyHolder::default()),
            groups: RefCell::default(),
        })
    }

    /// Puts the occupant in the occupant groups `groups`.
    pub fn in_groups(self: Rc<Self>, groups: &[u32]) -> Rc<Self> {
        self.groups.borrow_mut().extend_from_slice(groups);
        self
    }

    /// Seeds one property (builder form of [`FakePropertyHolder::set`]).
    pub fn with(self: Rc<Self>, id: u32, v: FakeValue) -> Rc<Self> {
        self.holder.set(id, v);
        self
    }

    /// The occupant as OccupantInterface. It is published as such, so a message that carries it erased to a bare handle still hands it to receivers that ask for an occupant.
    pub fn occupant(self: &Rc<Self>) -> Rc<dyn OccupantInterface> {
        let occ: Rc<dyn OccupantInterface> = self.clone();
        framework::concrete_slot::publish_role(&occ);
        occ
    }
}

impl Object for FakeOccupant {
    framework::interfaces! { FakeOccupant { dyn av_api::OccupantInterface, dyn Object } }
}

impl FakeOccupantInterface for FakeOccupant {
    fn init(&self) -> bool {
        true
    }
    fn shutdown(&self) -> bool {
        true
    }
    fn is_initialized(&self) -> bool {
        true
    }
    fn as_property_holder(&self) -> Option<Rc<dyn PropertyHolderInterface>> {
        Some(self.holder.clone())
    }
    fn get_type(&self) -> u32 {
        self.ty
    }
    fn get_position(&self, out: &mut [f32; 3]) {
        *out = self.position.get();
    }
    fn set_position(&self, pos: &[f32; 3]) {
        self.position.set(*pos);
    }
    fn get_bounding_box(&self, out_lo: &mut [f32; 3], out_hi: &mut [f32; 3]) {
        let (lo, hi) = self.bbox.get();
        *out_lo = lo;
        *out_hi = hi;
    }
    fn get_bounding_city_cells(&self, out: &mut GridRect<i32>) {
        *out = self.cells.get();
    }
    fn set_removal_flags(&self, flags: i32) {
        self.removal_flags.set(self.removal_flags.get() | flags);
    }
    fn unset_removal_flags(&self, flags: i32) {
        self.removal_flags.set(self.removal_flags.get() & !flags);
    }
    fn get_placeable_object(&self) -> Option<Rc<dyn PlaceableObject3DInterface>> {
        None
    }
    fn set_flag(&self, flag_bits: u32) {
        self.flags.set(self.flags.get() | flag_bits);
    }
    fn clear_flag(&self, flag_bits: u32) {
        self.flags.set(self.flags.get() & !flag_bits);
    }
    fn is_flag_set(&self, flag_bit: u32) -> bool {
        self.flags.get() & flag_bit != 0
    }
    fn get_flags(&self) -> u32 {
        self.flags.get()
    }
    fn is_occupant_group(&self, group: u32) -> bool {
        self.groups.borrow().contains(&group)
    }
}

/// An OccupantManagerInterface over a list of occupants. `GetOccupantsByStandardCityCells` answers the
/// ones whose `GetBoundingCityCells` meets the rect and that pass the filter; `InsertOccupant` and
/// `RemoveOccupant` change the list and are recorded.
#[derive(Default)]
pub struct FakeOccupantManager {
    pub occupants: RefCell<Vec<Rc<dyn OccupantInterface>>>,
    /// Every `InsertOccupant`, in order.
    pub inserted: RefCell<Vec<Rc<dyn OccupantInterface>>>,
    /// Every `RemoveOccupant`, in order.
    pub removed: RefCell<Vec<Rc<dyn OccupantInterface>>>,
}

impl FakeOccupantManager {
    pub fn new() -> FakeOccupantManager {
        FakeOccupantManager::default()
    }

    /// Adds an occupant to the city without recording it as inserted.
    pub fn seed(&self, o: Rc<dyn OccupantInterface>) {
        self.occupants.borrow_mut().push(o);
    }

    pub fn rc(self) -> Rc<FakeOccupantManager> {
        Rc::new(self)
    }

    fn position(&self, o: &Rc<dyn OccupantInterface>) -> Option<usize> {
        self.occupants.borrow().iter().position(|p| std::ptr::addr_eq(Rc::as_ptr(p), Rc::as_ptr(o)))
    }

    fn in_rect(
        &self,
        min: [i32; 2],
        max: [i32; 2],
        filter: Option<&Rc<dyn OccupantFilterInterface>>,
    ) -> Vec<Rc<dyn OccupantInterface>> {
        let all = self.occupants.borrow().clone();
        all.into_iter()
            .filter(|o| {
                let mut r = GridRect::<i32>::default();
                o.get_bounding_city_cells(&mut r);
                r.x1 <= max[0] && r.x2 >= min[0] && r.y1 <= max[1] && r.y2 >= min[1]
            })
            .filter(|o| filter.is_none_or(|f| f.is_occupant_included(Some(o))))
            .collect()
    }
}

impl Object for FakeOccupantManager {}

impl FakeOccupantManagerInterface for FakeOccupantManager {
    fn insert_occupant(&self, occupant: Option<&Rc<dyn OccupantInterface>>, _a1: u32) -> bool {
        let Some(o) = occupant else { return false };
        self.inserted.borrow_mut().push(o.clone());
        self.occupants.borrow_mut().push(o.clone());
        true
    }
    fn remove_occupant(&self, occupant: Option<&Rc<dyn OccupantInterface>>, _a1: bool, _a2: u32) -> bool {
        let Some(o) = occupant else { return false };
        self.removed.borrow_mut().push(o.clone());
        match self.position(o) {
            Some(i) => {
                self.occupants.borrow_mut().remove(i);
                true
            }
            None => false,
        }
    }
    fn find_occupant(
        &self,
        occupant: Option<&Rc<dyn OccupantInterface>>,
        _a1: bool,
        _a2: Option<&mut i32>,
        _a3: Option<&mut i32>,
    ) -> bool {
        occupant.is_some_and(|o| self.position(o).is_some())
    }
    fn get_occupants_by_standard_city_cells_filter(
        &self,
        out: &mut Vec<Rc<dyn OccupantInterface>>,
        min_cell: Option<&[i32; 2]>,
        max_cell: Option<&[i32; 2]>,
        filter: Option<&Rc<dyn OccupantFilterInterface>>,
        _a4: u32,
    ) -> bool {
        let (Some(min), Some(max)) = (min_cell, max_cell) else { return false };
        out.extend(self.in_rect(*min, *max, filter));
        true
    }
    fn get_first_occupant_by_standard_city_cell(
        &self,
        out: &mut Option<Rc<dyn OccupantInterface>>,
        x: i32,
        z: i32,
        occupant_type: u32,
    ) -> bool {
        let found = self.in_rect([x, z], [x, z], None).into_iter().find(|o| o.get_type() == occupant_type);
        let ok = found.is_some();
        *out = found;
        ok
    }
    fn get_first_occupant_by_standard_city_cell_filter(
        &self,
        out: &mut Option<Rc<dyn OccupantInterface>>,
        x: i32,
        z: i32,
        filter: Option<&Rc<dyn OccupantFilterInterface>>,
    ) -> bool {
        let found = self.in_rect([x, z], [x, z], filter).into_iter().next();
        let ok = found.is_some();
        *out = found;
        ok
    }
}
