//! Lot configuration. The state lives in `Cell`/`RefCell` because the `LotConfigurationInterface` methods take `&self`. Vectors returned by pointer (such as `GetFamilyIDArray`) are `Rc<Vec<..>>` and are swapped whole.
//! Known divergences:
//! - `IsCompatibleWith{Zone,Wealth,Purpose}Type` check the bit against the size of the `vector<bool>`. An index past the end gives `false` rather than reading undefined memory.
//! - `ConvertObjectArrayToProperties` would write `y = 0` into the object itself. Because the objects are `Rc<LotConfigObject>` with no interior mutation, the port swaps the `Rc` for a clone with the corrected `y`.
//! - Reads outside the property vector panic in Rust.

#![allow(clippy::new_without_default)]

use av_iface::prelude::RoleLookup;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use ::av_lib::property::PropertyHelp;
use av_iface::prelude::ctx;
use av_iface::*;
use framework::Object;
use framework::string::EngineString;

/// Interface ID of `Object`, the base COM interface.
pub const IID_IGZUNKNOWN: u32 = 0x00000001;

/// Exemplar type requested from the resource manager on load and save.
const IID_EXEMPLAR_RESOURCE: u32 = 0xa52160f5;

// Property IDs used on load and when saving to the property holder.
const P_EXEMPLAR_TYPE: u32 = 0x10;
const P_NAME: u32 = 0x20;
const P_VERSION: u32 = 0x88edc789;
const P_SIZE: u32 = 0x88edc790;
const P_FAMILY: u32 = 0x88edc791;
const P_MAX_SLOPE_BEFORE_FOUNDATION: u32 = 0x88edc792;
const P_ZONE_TYPES: u32 = 0x88edc793;
const P_WEALTH_TYPES: u32 = 0x88edc795;
const P_PURPOSE_TYPES: u32 = 0x88edc796;
const P_FENCES: u32 = 0x88edc797;
const P_RETAINING_WALLS: u32 = 0x88edc798;
const P_MAX_SLOPE: u32 = 0xe99b068c;
const P_DO_CONSTRUCTION: u32 = 0xe99b068d;
const P_MIN_SLOPE: u32 = 0x699b08a4;
const P_GROWTH_STAGE: u32 = 0x27812837;
const P_WATER: u32 = 0x89136440;
const P_REQUIRED_ROADS: u32 = 0x4a4a88f0;
const P_FOUNDATION: u32 = 0x88fcd877;
/// First property ID of the lot's objects. The loop runs up to `0x88edcd00`, exclusive.
const P_OBJECT_FIRST: u32 = 0x88edc900;
const P_OBJECT_END: u32 = 0x88edcd00;

/// Position tolerance used when correcting object positions (`0.040000003`).
const POS_EPS: f32 = 0.040000003;
/// 1/65536 as an `f64`, the scale factor for converting fixed-point values to floats.
const FIXED_TO_F: f64 = 1.52587890625e-5;

pub use av_iface::types::LotConfigObject as LotConfigurationObject;

#[cfg(test)]
thread_local! {
    /// Test-only fixed GUID source, so tests get deterministic values. The real GUID creator is time- and RNG-based and sleeps. Production code uses the framework's.
    static TEST_CREATE_GUID: Cell<Option<fn() -> u32>> = const { Cell::new(None) };
}

/// GUID creation used by `convert_properties_to_object_array`, taken from the framework's COM manager (`framework::class_registry::GZCOM::create_guid`). It needs the framework to be available.
fn create_guid() -> u32 {
    #[cfg(test)]
    if let Some(f) = TEST_CREATE_GUID.with(std::cell::Cell::get) {
        return f();
    }
    ctx().fw().com_ref().create_guid()
}

/// Zeroes the static `nPreviousGuid` (only for tests).
pub fn reset_previous_guid() {
    THREAD_STATE.with(|tls| tls.previous_guid.set(0));
}

use crate::thread_state::THREAD_STATE;
use framework::cast::*;
use framework::x86::cvttsd2si as cvtt_i32;

// cSCPropertyHelp::GetPropertyValue (Lib): av_lib only has the setters. Inline, as in av_advisors::my_sim_pool.
// Without the property: false and the output untouched.

/// Reads a `u8` property through the holder's uint8 getter.
fn get_u8(h: &dyn PropertyHolderInterface, id: u32, out: &mut u8) -> bool {
    match h.get_property(id) {
        Some(p) => p.get_property_value().get_val_uint8(out) & 0xff != 0,
        None => false,
    }
}
/// Reads a `u32` property through the holder's uint32 getter.
fn get_u32(h: &dyn PropertyHolderInterface, id: u32, out: &mut u32) -> bool {
    match h.get_property(id) {
        Some(p) => p.get_property_value().get_val_uint32(out) & 0xff != 0,
        None => false,
    }
}
/// Reads an `f32` property through the holder's float32 getter.
fn get_f32(h: &dyn PropertyHolderInterface, id: u32, out: &mut f32) -> bool {
    match h.get_property(id) {
        Some(p) => p.get_property_value().get_val_float32(out) & 0xff != 0,
        None => false,
    }
}
/// Reads a string property through the holder's string getter.
fn get_string(h: &dyn PropertyHolderInterface, id: u32, out: &mut EngineString) {
    if let Some(p) = h.get_property(id) {
        p.get_property_value().get_val_string(out);
    }
}
/// Reads a `u8` vector property, copies all its elements into `out`, and returns true.
fn get_u8_vec(h: &dyn PropertyHolderInterface, id: u32, out: &mut Vec<u8>) -> bool {
    let Some(p) = h.get_property(id) else { return false };
    let v = p.get_property_value();
    *out = v.uint8_values();
    true
}
/// Reads a `u32` vector property, copies all its elements into `out`, and returns true.
fn get_u32_vec(h: &dyn PropertyHolderInterface, id: u32, out: &mut Vec<u32>) -> bool {
    let Some(p) = h.get_property(id) else { return false };
    let v = p.get_property_value();
    *out = v.uint32_values();
    true
}

/// LotConfiguration.
pub struct LotConfiguration {
    /// ID (instance of the key)
    pub id: Cell<u32>,
    /// A string holding the name.
    pub name: RefCell<EngineString>,
    /// Size in cells.
    pub size_x: Cell<u8>,
    pub size_z: Cell<u8>,
    /// A list of families, as unsigned integers.
    pub family_ids: RefCell<Rc<Vec<u32>>>,
    pub maximum_slope: Cell<f32>,
    pub minimum_slope: Cell<f32>,
    pub maximum_slope_before_foundation: Cell<f32>,
    pub growth_stage: Cell<u8>,
    pub min_building_capacity: Cell<u16>,
    pub max_building_capacity: Cell<u16>,
    pub is_compatible_with_water: Cell<u8>,
    /// Lists of flags, 16, 4 and 9 bits respectively.
    pub zone_types: RefCell<Vec<bool>>,
    pub wealth_types: RefCell<Vec<bool>>,
    pub purpose_types: RefCell<Vec<bool>>,
    /// A list of unsigned integers, never filled in by this class.
    pub styles: RefCell<Vec<u32>>,
    /// A 16-bit value, zeroed along with `is_do_construction` in the constructor and in Shutdown.
    pub byte_d0: Cell<u8>,
    pub is_do_construction: Cell<u8>,
    /// Bits for the required roads.
    pub required_roads: Cell<u8>,
    /// A list of lot configuration objects (each `Rc` holds a [`LotConfigurationObject`]).
    pub objects: RefCell<Rc<Vec<Rc<LotConfigObject>>>>,
    /// Retaining walls.
    pub retaining_wall_ids: RefCell<Rc<Vec<u32>>>,
    /// Fences.
    pub fence_ids: RefCell<Rc<Vec<u32>>>,
    /// A list of `GridRect<i8>` values.
    pub fence_positions: RefCell<Rc<Vec<GridRect<i8>>>>,
    /// Taken when the configuration is built: orders it among the others in the game's
    /// configuration sets ([`LotConfigurationInterface::creation_serial`]).
    creation_serial: u64,
}

framework::concrete_slot!(LotConfiguration);

impl LotConfiguration {
    /// Creates a new lot configuration with default state, wrapped in an `Rc`.
    pub fn new() -> Rc<Self> {
        {
            let rc = Rc::new(LotConfiguration {
                id: Cell::new(0),
                name: RefCell::new(EngineString::new()),
                size_x: Cell::new(0),
                size_z: Cell::new(0),
                family_ids: RefCell::new(Rc::new(Vec::new())),
                // Default maximum slope: 90.0, as the `f32` bit pattern `0x42b40000` (decimal 1119092736). The following field stays zero.
                maximum_slope: Cell::new(f32::from_bits(0x42b40000)),
                minimum_slope: Cell::new(0.0),
                maximum_slope_before_foundation: Cell::new(f32::from_bits(0x42b40000)),
                growth_stage: Cell::new(1),
                min_building_capacity: Cell::new(65535),
                max_building_capacity: Cell::new(0),
                is_compatible_with_water: Cell::new(0),
                zone_types: RefCell::new(vec![false; 16]),
                wealth_types: RefCell::new(vec![false; 4]),
                purpose_types: RefCell::new(vec![false; 9]),
                styles: RefCell::new(Vec::new()),
                byte_d0: Cell::new(0),
                is_do_construction: Cell::new(0),
                required_roads: Cell::new(8),
                objects: RefCell::new(Rc::new(Vec::new())),
                retaining_wall_ids: RefCell::new(Rc::new(Vec::new())),
                fence_ids: RefCell::new(Rc::new(Vec::new())),
                fence_positions: RefCell::new(Rc::new(Vec::new())),
                creation_serial: framework::libcxx::next_creation_serial(),
            });
            LotConfiguration::publish_concrete(&rc);
            rc
        }
    }

    /// Initialises the configuration and returns true.
    pub fn init(&self) -> bool {
        true
    }

    /// Shutdown. Writing 65535 to the minimum building capacity as a 4-byte value also zeroes the maximum building capacity. Styles are left unchanged, as the `r4_o0_04` fixture expects.
    /// Destruction is Shutdown plus freeing the vectors. Here the freeing is done by Rust's `Drop`.
    pub fn shutdown(&self) -> bool {
        self.id.set(0);
        *self.name.borrow_mut() = EngineString::new();
        self.size_x.set(0);
        self.size_z.set(0);
        *self.family_ids.borrow_mut() = Rc::new(Vec::new());
        // The 8-byte write of `0x42b40000` also zeroes the minimum slope field.
        self.maximum_slope.set(f32::from_bits(0x42b40000));
        self.minimum_slope.set(0.0);
        self.maximum_slope_before_foundation.set(f32::from_bits(0x42b40000));
        self.growth_stage.set(1);
        self.min_building_capacity.set(65535);
        self.max_building_capacity.set(0);
        self.is_compatible_with_water.set(0);
        *self.zone_types.borrow_mut() = vec![false; 16];
        *self.wealth_types.borrow_mut() = vec![false; 4];
        *self.purpose_types.borrow_mut() = vec![false; 9];
        self.byte_d0.set(0);
        self.is_do_construction.set(0);
        self.required_roads.set(8);
        *self.objects.borrow_mut() = Rc::new(Vec::new());
        *self.retaining_wall_ids.borrow_mut() = Rc::new(Vec::new());
        *self.fence_ids.borrow_mut() = Rc::new(Vec::new());
        *self.fence_positions.borrow_mut() = Rc::new(Vec::new());
        true
    }

    /// Converts the holder's properties into the object array.
    pub fn convert_properties_to_object_array(
        holder: &dyn PropertyHolderInterface,
        out: &mut Vec<LotConfigurationObject>,
        version: u8,
        detail: u8,
    ) {
        out.clear();
        let min_detail = (u32::from(detail)) << 4;
        let mut v: Vec<u32> = Vec::new();
        let mut id = P_OBJECT_FIRST;
        while id < P_OBJECT_END {
            if !get_u32_vec(holder, id, &mut v) {
                break;
            }
            id = id.wrapping_add(1);
            // Version 1 rows carry 11 fixed words before the ids, later versions 12. A shorter (modded or
            // corrupt) row is skipped instead of indexing past its end.
            let first_rep = if version <= 1 { 11 } else { 12 };
            if v.len() < first_rep {
                continue;
            }
            let f = |i: usize| (f64::from(v[i].cast_signed()) * FIXED_TO_F).to_f32_lossy();
            let mut o = LotConfigurationObject {
                kind: v[0].trunc::<u8>(),
                flags_1: v[1].trunc::<u8>(),
                byte_2: v[2].trunc::<u8>(),
                flags_3: (v[2] >> 31) as u8,
                x: f(3),
                y: f(4),
                z: f(5),
                rect_18: f(6),
                rect_1c: f(7),
                rect_10: f(8),
                rect_14: f(9),
                dword_20: v[10],
                ..Default::default()
            };

            if version <= 1 {
                let mut g = THREAD_STATE.with(|tls| std::cell::Cell::get(&tls.previous_guid));
                if g == 0 {
                    g = create_guid();
                }
                g = g.wrapping_add(1);
                THREAD_STATE.with(|tls| tls.previous_guid.set(g));
                o.object_id = g;
            } else {
                o.object_id = v[11];
            }
            o.ids = v[first_rep..].to_vec();
            if o.kind == 0 || min_detail > u32::from(o.flags_1 & 0x30) {
                out.push(o);
            }
        }
    }

    /// Corrects object positions within the given rectangle. `None` is treated as a null pointer, and the function returns `false`.
    pub fn correct_object_positions(objs: Option<&mut [LotConfigurationObject]>, r: &Rect2D) -> bool {
        let Some(objs) = objs else { return false };
        if objs.is_empty() {
            return false;
        }
        let min_x = r.left + POS_EPS;
        let min_z = POS_EPS + r.top;
        let max_x = r.right + -POS_EPS;
        let max_z = -POS_EPS + r.bottom;
        let mut changed = false;
        for o in objs.iter_mut() {
            let x = o.x;
            let tx = if min_x > x {
                Some(min_x)
            } else if x > max_x {
                Some(max_x)
            } else {
                None
            };
            let moved_x = if let Some(t) = tx {
                let d = t - x;
                o.x = x + d;
                o.rect_18 += d;
                o.rect_10 += d;
                true
            } else {
                false
            };
            let z = o.z;
            let tz = if min_z > z {
                Some(min_z)
            } else if z > max_z {
                Some(max_z)
            } else {
                None
            };
            if let Some(t) = tz {
                let d = t - z;
                o.z = z + d;
                o.rect_1c += d;
                o.rect_14 += d;
                changed = true;
            } else if moved_x {
                changed = true;
            }
        }
        changed
    }

    /// Writes the objects back to the holder. Any object whose type is not 1, or whose `y` is negative, has `y = 0` written into the caller's slice.
    pub fn convert_object_array_to_properties(
        holder: &dyn PropertyHolderInterface,
        objs: &mut [LotConfigurationObject],
    ) {
        let mut k: u32 = 0;
        for o in objs.iter_mut() {
            if o.kind == 3 {
                continue;
            }
            let mut v: Vec<u32> = Vec::new();
            v.push(u32::from(o.kind));
            v.push(u32::from(o.flags_1));
            v.push(if o.flags_3 == 0 { u32::from(o.byte_2) } else { u32::from(o.byte_2) | 0x8000_0000 });
            // `y` is kept only when the type is 1 and `y` is not negative.
            if o.kind != 1 || 0.0f32 > o.y {
                o.y = 0.0;
            }
            for f in [o.x, o.y, o.z, o.rect_18, o.rect_1c, o.rect_10, o.rect_14] {
                v.push(cvtt_i32(f64::from(f) * 65536.0).cast_unsigned());
            }
            v.push(o.dword_20);
            v.push(o.object_id);
            v.extend_from_slice(&o.ids);
            PropertyHelp::set_property_value_uint32_array(holder, P_OBJECT_FIRST.wrapping_add(k), &v);
            k += 1;
        }
    }

    /// The objects in `objects` as values (clones of the `Rc`s).
    fn objects_vec(&self) -> Vec<LotConfigurationObject> {
        self.objects.borrow().iter().map(|o| (**o).clone()).collect()
    }

    fn set_objects(&self, v: Vec<LotConfigurationObject>) {
        *self.objects.borrow_mut() = Rc::new(v.into_iter().map(Rc::new).collect());
    }

    fn first_of_kind(&self, k: u8) -> Option<Rc<LotConfigObject>> {
        self.objects.borrow().iter().find(|o| kind_of(o) == k).cloned()
    }

    /// Lists the indices of the set bits as `u8` values, for saving to the holder.
    fn bit_indices(bits: &[bool]) -> Vec<u8> {
        (0..bits.len()).filter(|&i| bits[i]).map(framework::cast::IntCast::trunc::<u8>).collect()
    }

    /// Saves this configuration into the given property holder, if there is one.
    pub fn save_to_property_holder(&self, holder: Option<&dyn PropertyHolderInterface>) -> bool {
        let Some(h) = holder else { return false };
        h.remove_all_properties(false);
        PropertyHelp::set_property_value_uint32(h, P_EXEMPLAR_TYPE, 0x10);
        PropertyHelp::set_property_value_string(h, P_NAME, &self.name.borrow());
        PropertyHelp::set_property_value_uint8(h, P_VERSION, 2);
        PropertyHelp::set_property_value_uint8_array(h, P_SIZE, &[self.size_x.get(), self.size_z.get()]);
        let fam = self.family_ids.borrow().clone();
        if !fam.is_empty() {
            PropertyHelp::set_property_value_uint32_array(h, P_FAMILY, &fam);
        }
        PropertyHelp::set_property_value_float32(
            h,
            P_MAX_SLOPE_BEFORE_FOUNDATION,
            self.maximum_slope_before_foundation.get(),
        );
        PropertyHelp::set_property_value_float32(h, P_MAX_SLOPE, self.maximum_slope.get());
        PropertyHelp::set_property_value_float32(h, P_MIN_SLOPE, self.minimum_slope.get());
        PropertyHelp::set_property_value_uint8(h, P_GROWTH_STAGE, self.growth_stage.get());
        if self.is_compatible_with_water.get() != 0 {
            PropertyHelp::set_property_value_uint8(h, P_WATER, 1);
        }
        for (bits, id) in [
            (&self.zone_types, P_ZONE_TYPES),
            (&self.wealth_types, P_WEALTH_TYPES),
            (&self.purpose_types, P_PURPOSE_TYPES),
        ] {
            let b = bits.borrow();
            if !b.is_empty() {
                PropertyHelp::set_property_value_uint8_array(h, id, &Self::bit_indices(&b));
            }
        }
        if self.is_do_construction.get() != 0 {
            PropertyHelp::set_property_value_uint8(h, P_DO_CONSTRUCTION, 1);
        }
        let mut objs = self.objects_vec();
        for o in &objs {
            if o.kind == 3 {
                if o.dword_20 != 0 {
                    PropertyHelp::set_property_value_uint32(h, P_FOUNDATION, o.dword_20);
                    break;
                }
                if let Some(&first) = o.ids.first() {
                    PropertyHelp::set_property_value_uint32(h, P_FOUNDATION, first);
                    break;
                }
            }
        }
        let walls = self.retaining_wall_ids.borrow().clone();
        if !walls.is_empty() {
            PropertyHelp::set_property_value_uint32_array(h, P_RETAINING_WALLS, &walls);
        }
        let fences = self.fence_ids.borrow().clone();
        if !fences.is_empty() {
            let pos = self.fence_positions.borrow().clone();
            let mut v: Vec<u32> = Vec::new();
            v.push(fences.len().trunc::<u32>());
            v.extend_from_slice(&fences);
            v.push(pos.len().trunc::<u32>());
            for r in pos.iter() {
                for b in [r.x1, r.y1, r.x2, r.y2] {
                    v.push(i32::from(b).cast_unsigned());
                }
            }
            PropertyHelp::set_property_value_uint32_array(h, P_FENCES, &v);
        }
        PropertyHelp::set_property_value_uint8(h, P_REQUIRED_ROADS, self.required_roads.get());
        let before = objs.clone();
        Self::convert_object_array_to_properties(h, &mut objs);
        if objs != before {
            self.set_objects(objs);
        }
        true
    }

    /// Reads a list of `u8` indices from the holder and sets the matching bits. Indices at or beyond `bits.len()` are ignored.
    fn load_bits(h: &dyn PropertyHolderInterface, id: u32, bits: &RefCell<Vec<bool>>, tmp: &mut Vec<u8>) {
        if get_u8_vec(h, id, tmp) {
            let mut b = bits.borrow_mut();
            for &i in tmp.iter() {
                if (i as usize) < b.len() {
                    b[i as usize] = true;
                }
            }
        }
    }

    /// Core of loading from a property holder, after the resource has been resolved. Returns the version read, or 0 if there is no version.
    pub fn load_from_property_holder(&self, h: &dyn PropertyHolderInterface, instance: u32, detail: u8) -> u8 {
        let mut version: u8 = 0;
        let mut flag: u8 = 0;
        let mut bytes: Vec<u8> = Vec::new();
        let mut words: Vec<u32> = Vec::new();
        self.shutdown();
        get_string(h, P_NAME, &mut self.name.borrow_mut());
        self.id.set(instance);
        get_u8(h, P_VERSION, &mut version);
        if version == 0 {
            return 0;
        }
        if get_u8_vec(h, P_SIZE, &mut bytes) && bytes.len() >= 2 {
            self.size_x.set(bytes[0]);
            self.size_z.set(bytes[1]);
        }
        let mut fam = Vec::new();
        get_u32_vec(h, P_FAMILY, &mut fam);
        *self.family_ids.borrow_mut() = Rc::new(fam);
        for (id, c) in [
            (P_MAX_SLOPE_BEFORE_FOUNDATION, &self.maximum_slope_before_foundation),
            (P_MAX_SLOPE, &self.maximum_slope),
            (P_MIN_SLOPE, &self.minimum_slope),
        ] {
            let mut f = c.get();
            get_f32(h, id, &mut f);
            c.set(f);
        }
        let mut g = self.growth_stage.get();
        get_u8(h, P_GROWTH_STAGE, &mut g);
        self.growth_stage.set(g);
        let ok = get_u8(h, P_WATER, &mut flag);
        self.is_compatible_with_water.set(u8::from((flag != 0) & ok));
        Self::load_bits(h, P_ZONE_TYPES, &self.zone_types, &mut bytes);
        Self::load_bits(h, P_WEALTH_TYPES, &self.wealth_types, &mut bytes);
        Self::load_bits(h, P_PURPOSE_TYPES, &self.purpose_types, &mut bytes);
        let ok = get_u8(h, P_DO_CONSTRUCTION, &mut flag);
        self.is_do_construction.set(u8::from((flag != 0) & ok));
        let mut walls = Vec::new();
        get_u32_vec(h, P_RETAINING_WALLS, &mut walls);
        *self.retaining_wall_ids.borrow_mut() = Rc::new(walls);
        if get_u32_vec(h, P_FENCES, &mut words) && words.len() >= 2 {
            let n = words[0];
            let mut fences = Vec::new();
            // Reads from words[2] (Save writes from words[1]): bug of the original, kept.
            let mut next = 2usize;
            // A fence count that does not fit the row is a malformed row: keep the fences it really holds.
            let n = if n as usize > words.len().saturating_sub(2) { 0 } else { n };
            if n != 0 {
                let mut k = 3u32;
                loop {
                    fences.push(words[(k - 1) as usize]);
                    if k - 2 >= n {
                        break;
                    }
                    k += 1;
                }
                next = k as usize;
            }
            *self.fence_ids.borrow_mut() = Rc::new(fences);
            if words.len() > next {
                let m = words[next];
                let mut pos = Vec::new();
                for j in 0..m as usize {
                    let b = next + 1 + 4 * j;
                    if b + 3 >= words.len() {
                        break;
                    }
                    pos.push(GridRect {
                        x1: words[b].trunc::<i8>(),
                        y1: words[b + 1].trunc::<i8>(),
                        x2: words[b + 2].trunc::<i8>(),
                        y2: words[b + 3].trunc::<i8>(),
                    });
                }
                *self.fence_positions.borrow_mut() = Rc::new(pos);
            }
        }
        let mut roads = self.required_roads.get();
        get_u8(h, P_REQUIRED_ROADS, &mut roads);
        self.required_roads.set(roads);
        if roads & 8 == 0 {
            // Marks a road as required on the south edge (bit 8). No diagnostic message is emitted for it.
            self.required_roads.set(roads | 8);
        }
        let mut objs = Vec::new();
        Self::convert_properties_to_object_array(h, &mut objs, version, detail);
        let r = Rect2D {
            right: ((i32::from(self.size_x.get())) << 4).to_f32_lossy(),
            bottom: ((i32::from(self.size_z.get())) << 4).to_f32_lossy(),
            left: 0.0,
            top: 0.0,
        };
        Self::correct_object_positions(Some(&mut objs), &r);
        let mut foundation = 0u32;
        if get_u32(h, P_FOUNDATION, &mut foundation) {
            objs.push(LotConfigurationObject {
                kind: 3,
                x: 0.5,
                y: 0.0,
                z: 0.5,
                rect_10: 0.6,
                rect_14: f32::from_bits(0x3f19999a),
                rect_18: f32::from_bits(0x3ecccccd),
                rect_1c: f32::from_bits(0x3ecccccd),
                dword_20: foundation,
                // This value comes from uninitialized stack memory in the original.
                object_id: 0,
                ..Default::default()
            });
        }
        self.set_objects(objs);
        version
    }
}

/// Kind of an object in the list.
fn kind_of(o: &LotConfigObject) -> u8 {
    o.kind
}

/// This IID exists only in Avenue, not in the original binary of [`LotConfiguration`].
/// Unlike the original game, the lot configuration manager writes the concrete fields that
/// `InitBuildingInformation` fills through it.
pub const IID_PORT_LOT_CONFIGURATION: u32 = 0xffff_0d83;
impl framework::object::InterfaceId for LotConfiguration {
    const IID: u32 = IID_PORT_LOT_CONFIGURATION;
}
framework::role_slot!(LotConfiguration);

impl Object for LotConfiguration {
    // Exposes the interfaces with IDs 1 and `0x68edbebc`, both at offset 0 of the object.
    framework::interfaces! { LotConfiguration {
        dyn Object,
        dyn LotConfigurationInterface,
        struct LotConfiguration,
    } }
}

impl LotConfigurationInterface for LotConfiguration {
    fn creation_serial(&self) -> u64 {
        self.creation_serial
    }
    /// Returns this configuration's ID.
    fn get_id(&self) -> i32 {
        self.id.get().cast_signed()
    }
    /// Writes the name into the output string.
    fn get_name(&self, out_name: &mut EngineString) {
        out_name.copy_from(&self.name.borrow());
    }
    /// Returns whether this configuration belongs to the given family ID.
    fn belongs_to_family(&self, family_id: u32) -> bool {
        self.family_ids.borrow().contains(&family_id)
    }
    /// Returns the family ID list, shared via `Rc`.
    fn get_family_id_array(&self) -> Rc<Vec<u32>> {
        self.family_ids.borrow().clone()
    }
    /// Writes the size into the two output values.
    fn get_size(&self, out_size_x: &mut u32, out_size_z: &mut u32) {
        *out_size_x = u32::from(self.size_x.get());
        *out_size_z = u32::from(self.size_z.get());
    }
    /// Returns the maximum slope.
    fn get_maximum_slope(&self) -> f32 {
        self.maximum_slope.get()
    }
    fn get_minimum_slope(&self) -> f32 {
        self.minimum_slope.get()
    }
    fn get_maximum_slope_before_foundation(&self) -> f32 {
        self.maximum_slope_before_foundation.get()
    }
    fn get_growth_stage(&self) -> i32 {
        i32::from(self.growth_stage.get())
    }
    fn get_min_building_capacity(&self) -> i32 {
        i32::from(self.min_building_capacity.get())
    }
    fn get_max_building_capacity(&self) -> i32 {
        i32::from(self.max_building_capacity.get())
    }
    fn is_compatible_with_water(&self) -> bool {
        self.is_compatible_with_water.get() != 0
    }
    fn is_compatible_with_zone_type(&self, zone_type: i32) -> bool {
        self.zone_types.borrow().get(zone_type.wrap::<usize>()).copied().unwrap_or(false)
    }
    fn is_compatible_with_wealth_type(&self, wealth_type: i32) -> bool {
        self.wealth_types.borrow().get(wealth_type.wrap::<usize>()).copied().unwrap_or(false)
    }
    fn is_compatible_with_purpose_type(&self, purpose_type: i32) -> bool {
        self.purpose_types.borrow().get(purpose_type.wrap::<usize>()).copied().unwrap_or(false)
    }
    fn is_compatible_with_style(&self, style_id: u32) -> bool {
        self.styles.borrow().contains(&style_id)
    }
    /// Always returns `true`; the monopoly piece use argument is ignored.
    fn is_compatible_with_monopoly_piece_use(&self, _a0: u32) -> bool {
        true
    }
    fn is_do_construction(&self) -> bool {
        self.is_do_construction.get() != 0
    }
    /// Reports the required roads as four flag bits taken from the configuration's stored bit field.
    fn get_required_roads(&self, out_roads: &mut Vec<bool>) {
        if out_roads.len() != 4 {
            out_roads.resize(4, false);
        }
        let b = self.required_roads.get();
        for (i, slot) in out_roads.iter_mut().enumerate() {
            *slot = (b >> i) & 1 != 0;
        }
    }
    fn get_lot_configuration_object_count(&self) -> u64 {
        self.objects.borrow().len() as u64
    }
    /// Returns a shared handle to the stored array of lot configuration objects.
    fn get_lot_configuration_object_array(&self) -> Rc<Vec<Rc<LotConfigObject>>> {
        self.objects.borrow().clone()
    }
    /// Returns the primary object of type 0.
    fn get_primary_building_configuration_object(&self) -> Option<Rc<LotConfigObject>> {
        self.first_of_kind(0)
    }
    /// Returns the primary object of type 2.
    fn get_primary_base_configuration_object(&self) -> Option<Rc<LotConfigObject>> {
        self.first_of_kind(2)
    }
    /// Returns the primary object of type 3.
    fn get_primary_foundation_configuration_object(&self) -> Option<Rc<LotConfigObject>> {
        self.first_of_kind(3)
    }
    /// Compares each object's type byte against the given integer.
    fn has_objects_of_type(&self, object_type: i32) -> bool {
        self.objects.borrow().iter().any(|o| i32::from(kind_of(o)) == object_type)
    }
    /// Returns a shared handle to the stored array of retaining wall IDs.
    fn get_retaining_wall_id_array(&self) -> Rc<Vec<u32>> {
        self.retaining_wall_ids.borrow().clone()
    }
    /// Returns a shared handle to the stored array of fence IDs.
    fn get_fence_id_array(&self) -> Rc<Vec<u32>> {
        self.fence_ids.borrow().clone()
    }
    /// Returns a shared handle to the stored array of fence segment positions.
    fn get_fence_segment_position_array(&self) -> Rc<Vec<GridRect<i8>>> {
        self.fence_positions.borrow().clone()
    }
    fn load(&self, key: &PersistResourceKey, preferences: u8) -> bool {
        let rm = ::av_res::exemplar_cache::sp_rm_slots().expect("SL::spRM");
        let Some(res) = rm.get_resource(key, IID_EXEMPLAR_RESOURCE) else { return false };
        let ex = res.role::<dyn ResExemplarInterface>().expect("cISCResExemplar");
        let h = ex.as_isc_property_holder().expect("AsISCPropertyHolder (+0x30)");
        let version = self.load_from_property_holder(&*h, key.instance_id, preferences);
        if version == 0 {
            return false;
        }
        if version != 2 {
            // In the original version, the resource manager's `find_db_segment_for_key` call does not check
            // its return value, and the original zeroes `seg` at the start. Then `save` is called on this
            // object with the same key and segment, and its result is ignored.
            let seg = rm.find_db_segment_for_key(key);
            self.save(key, seg.as_ref());
        }
        true
    }
    /// Without a persistence manager (`spRM`), returns `false`.
    /// Looks up the existing exemplar resource for the key (type 0xa52160f5); if none exists, creates a new exemplar and sets its key.
    /// Saves the configuration into the exemplar's property holder, then queries that holder for the resource interface (0x456b8f1d) and saves it through the persistence manager with the key and segment.
    /// Resource and exemplar handles are released by dropping their `Rc`s.
    fn save(&self, key: &PersistResourceKey, persist_db_segment: Option<&Rc<dyn PersistDBSegment>>) -> bool {
        let Some(rm) = ::av_res::exemplar_cache::sp_rm_slots() else { return false };
        let ex: Rc<dyn ResExemplarInterface> = if let Some(res) = rm.get_resource(key, IID_EXEMPLAR_RESOURCE) {
            res.role::<dyn ResExemplarInterface>().expect("cISCResExemplar")
        } else {
            let ex = ::av_lib::sc_res_exemplar::ResExemplar::new();
            framework::refcount::add_ref(ex.as_ref()); // Takes an extra reference on the newly created exemplar.
            ResExemplarInterface::set_key(&*ex, key);
            ex
        };
        let h = ex.as_isc_property_holder().expect("AsISCPropertyHolder (+0x30)");
        if !self.save_to_property_holder(Some(&*h)) {
            return false;
        }
        let Some(res) =
            ::av_lib::sc_res_exemplar::ResExemplar::concrete(&h).map(|e| e as Rc<dyn PersistResourceInterface>)
        else {
            return false;
        };
        rm.save_resource(&res, key, persist_db_segment)
    }
}

#[cfg(test)]
mod tests_parse;

#[cfg(test)]
mod tests_lifetime {
    use super::*;

    /// Behaviour: a lot configuration keeps its data while anyone still holds it; a paired
    /// reference and release from a reader changes nothing.
    /// Why: the original's lots and configuration manager each hold a counted reference, so a
    /// reader's release is never the last one. Here those owners are the `Rc`, so the
    /// configuration has no count of its own to run down to a shutdown.
    #[test]
    fn a_reader_releasing_a_held_configuration_does_not_shut_it_down() {
        let cfg = LotConfiguration::new();
        cfg.id.set(7);
        cfg.growth_stage.set(5);
        let owner = cfg.clone();
        framework::refcount::add_ref(&*cfg);
        framework::refcount::release(&*cfg);
        assert_eq!(owner.id.get(), 7);
        assert_eq!(owner.growth_stage.get(), 5);
    }
}

#[cfg(test)]
mod tests_malformed_rows {
    use super::*;
    use ::av_lib::property::PropertyHolder;

    /// Rows shorter than the fixed words of their version are skipped, never indexed past the end.
    #[test]
    fn short_object_rows_are_skipped() {
        for (version, len) in [(2u8, 10usize), (2, 11), (1, 10)] {
            let h = PropertyHolder::new();
            PropertyHelp::set_property_value_uint32_array(&h, P_OBJECT_FIRST, &vec![0u32; len]);
            let mut out = Vec::new();
            LotConfiguration::convert_properties_to_object_array(&h, &mut out, version, 0);
            assert!(out.is_empty(), "version {version} len {len}");
        }
    }

    /// A version-1 row of exactly 11 words is valid (no ids) and still parses.
    #[test]
    fn minimal_version_1_row_parses() {
        TEST_CREATE_GUID.with(|c| c.set(Some(|| 100)));
        reset_previous_guid();
        let h = PropertyHolder::new();
        PropertyHelp::set_property_value_uint32_array(&h, P_OBJECT_FIRST, &[0u32; 11]);
        let mut out = Vec::new();
        LotConfiguration::convert_properties_to_object_array(&h, &mut out, 1, 0);
        TEST_CREATE_GUID.with(|c| c.set(None));
        assert_eq!(out.len(), 1);
    }
}
