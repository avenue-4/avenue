use std::sync::atomic::{AtomicI32, Ordering};

use av_iface::*;

/// Model LOD offset, starting at 0.
pub static N_MODEL_LOD_OFFSET: AtomicI32 = AtomicI32::new(0);

/// LOD for each zoom level, with one row per offset.
pub const N_MODEL_LOD_FROM_ZOOM: [[u32; 5]; 3] = [[0, 1, 2, 3, 4], [0, 1, 2, 3, 3], [0, 0, 1, 2, 3]];

fn model_lod(zoom: i32) -> u32 {
    N_MODEL_LOD_FROM_ZOOM[N_MODEL_LOD_OFFSET.load(Ordering::Relaxed).wrap::<usize>()][zoom.wrap::<usize>()]
}

/// Computes the index as `a2 + a1 * 4`.
pub fn zoom_and_rotation_to_index(zoom: i32, rotation: i32) -> i32 {
    rotation.wrapping_add(zoom.wrapping_mul(4))
}

/// Reduces `(a5 * 3 + (a7 ? 0 : a6)) % 4` using C remainder semantics, so the result takes the sign of the dividend.
fn rotation4(rotation: i32, offset: i32, ignore_offset: bool) -> i32 {
    rotation.wrapping_mul(3).wrapping_add(if ignore_offset { 0 } else { offset }) % 4
}

/// Returns the model instance ID for the given index into the vector.
/// An index past the end of the vector panics.
#[allow(clippy::too_many_arguments)]
pub fn get_model_instance_id_vec(
    v: &[u32],
    kind: u32,
    i: u32,
    zoom: i32,
    rotation: i32,
    offset: i32,
    ignore_offset: bool,
    out_first: Option<&mut u32>,
    out_second: Option<&mut u32>,
) -> u32 {
    let at = |k: u32| v[k as usize];
    let (first, second, id) = if kind.wrapping_sub(0x2781_2820) <= 3 {
        let lod = model_lod(zoom);
        match kind {
            0x2781_2820 => (at(i), at(i.wrapping_add(1)), at(i.wrapping_add(2))),
            0x2781_2821 => {
                let third = at(i.wrapping_add(2));
                let inst = if third == 0 {
                    0
                } else {
                    third.wrapping_add(
                        ((rotation4(rotation, offset, ignore_offset) << 4).cast_unsigned()).wrapping_add(lod << 8),
                    )
                };
                (at(i), at(i.wrapping_add(1)), inst)
            }
            0x2781_2822 => {
                let idx = zoom_and_rotation_to_index(lod.cast_signed(), rotation4(rotation, offset, ignore_offset))
                    .cast_unsigned();
                (at(i), at(i.wrapping_add(1)), at(i.wrapping_add(idx).wrapping_add(2)))
            }
            _ => (at(i), at(i.wrapping_add(1)), at(i.wrapping_add(lod).wrapping_add(2))),
        }
    } else {
        (0, 0, 0)
    };
    if let Some(o) = out_first {
        *o = first;
    }
    if let Some(o) = out_second {
        *o = second;
    }
    id
}

/// Computes the property-1 instance as `(a2 << 8) + a1 + (a3 << 4)`.
pub fn get_model_property1_instance(base: u32, zoom: i32, selection: i32) -> u32 {
    ((zoom << 8).cast_unsigned()).wrapping_add(base).wrapping_add((selection << 4).cast_unsigned())
}

use av_iface::get_property_value as get_property_u32;
use framework::cast::*;

/// Reads the property's value into a vector: looks up the property, then reads the variant's count and uint32 array.
fn get_property_vec(h: &dyn PropertyHolderInterface, id: u32, out: &mut Vec<u32>) -> bool {
    let Some(p) = h.get_property(id) else { return false };
    let var = p.get_property_value();
    *out = var.uint32_values();
    true
}

fn push_model(out: &mut Vec<u32>, floats: &mut Option<&mut Vec<f32>>, id: u32) {
    out.push(id);
    if let Some(f) = floats.as_deref_mut() {
        f.clear();
        f.extend([0.0f32; 3]);
    }
}

/// Zoom mask 0x0abfc024, then the model properties 0x27812820..0x27812825 (+ 0x100 at night), in that
/// order.
#[allow(clippy::too_many_arguments)]
pub fn get_all_model_instance_ids_holder(
    out: &mut Vec<u32>,
    mut floats: Option<&mut Vec<f32>>,
    h: &dyn PropertyHolderInterface,
    night: bool,
    zoom: i32,
    rotation: i32,
    offset: i32,
    ignore_offset: bool,
    start_index: u32,
    mut out_first: Option<&mut u32>,
    mut out_second: Option<&mut u32>,
) {
    let mut l = Vec::new();
    out.clear();
    if let Some(f) = floats.as_deref_mut() {
        f.clear();
    }
    let mut mask = 0u32;
    if get_property_u32(h, 0x0abf_c024, &mut mask) && (mask >> (zoom.cast_unsigned() & 31)) & 1 == 0 {
        return;
    }
    let base = (u32::from(night)) << 8;
    let set = |o: &mut Option<&mut u32>, v: u32| {
        if let Some(o) = o.as_deref_mut() {
            *o = v;
        }
    };
    let rot_inst = |l: &[u32]| {
        if l[2] == 0 {
            0
        } else {
            l[2].wrapping_add(
                ((rotation4(rotation, offset, ignore_offset) << 4).cast_unsigned()).wrapping_add(model_lod(zoom) << 8),
            )
        }
    };
    if get_property_vec(h, base.wrapping_add(0x2781_2820), &mut l) {
        set(&mut out_first, l[0]);
        set(&mut out_second, l[1]);
        push_model(out, &mut floats, l[2]);
    } else if get_property_vec(h, base | 0x2781_2821, &mut l) {
        let id = rot_inst(&l);
        set(&mut out_first, l[0]);
        set(&mut out_second, l[1]);
        push_model(out, &mut floats, id);
    } else if get_property_vec(h, base | 0x2781_2822, &mut l) {
        let id = get_model_instance_id_vec(
            &l,
            0x2781_2822,
            0,
            zoom,
            rotation,
            offset,
            ignore_offset,
            out_first.as_deref_mut(),
            out_second.as_deref_mut(),
        );
        push_model(out, &mut floats, id);
    } else if get_property_vec(h, base | 0x2781_2823, &mut l) {
        let id = l[(model_lod(zoom) + 2) as usize];
        set(&mut out_first, l[0]);
        set(&mut out_second, l[1]);
        push_model(out, &mut floats, id);
    } else if get_property_vec(h, base | 0x2781_2824, &mut l) {
        let n = l.len().trunc::<u32>();
        if n < 5 {
            return;
        }
        let (mut count, mut idx) = (4u32, 0u32);
        loop {
            let first = l[idx as usize];
            let (x, y, z) = (
                l[idx as usize + 1].cast_signed(),
                l[idx as usize + 2].cast_signed(),
                l[idx as usize + 3].cast_signed(),
            );
            let t = l[count as usize];
            let step = if t | 1 == 0x2781_2821 {
                3
            } else if t == 0x2781_2823 {
                5
            } else if t == 0x2781_2822 {
                30
            } else {
                break;
            };
            let pos = idx + 5;
            idx = step + pos;
            if idx > n {
                break;
            }
            if first == start_index {
                let id = get_model_instance_id_vec(
                    &l,
                    t,
                    pos,
                    zoom,
                    rotation,
                    offset,
                    ignore_offset,
                    out_first.as_deref_mut(),
                    out_second.as_deref_mut(),
                );
                out.push(id);
                if let Some(f) = floats.as_deref_mut() {
                    f.push((f64::from(x) * 1.52587890625e-5).to_f32_lossy());
                    f.push((f64::from(y) * 1.52587890625e-5).to_f32_lossy());
                    f.push((f64::from(z) * 1.52587890625e-5).to_f32_lossy());
                }
            }
            count = idx + 4;
            if count >= n {
                break;
            }
        }
    } else if get_property_vec(h, base | 0x2781_2825, &mut l) {
        let id = rot_inst(&l);
        set(&mut out_first, l[0]);
        set(&mut out_second, l[1]);
        push_model(out, &mut floats, id.wrapping_add(start_index << 16));
    }
}

/// Both outputs start at 0. The first occupant interface that answers fills them, checked in this order:
/// building (sets orientation), prop (sets orientation and state), flora (sets orientation and state), landfill (sets orientation), foundation (sets orientation).
/// The queried interface is dropped when the Rc goes out of scope.
/// Nothing is returned, as no caller uses a return value.
pub fn get_occupant_orientation_and_state(u: &dyn OccupantInterface, state: &mut u32, orientation: &mut i32) {
    *state = 0;
    *orientation = 0;
    debug_assert_eq!(IID_BUILDING_OCCUPANT, <dyn BuildingOccupantInterface as framework::object::InterfaceId>::IID);
    if let Some(b) = u.as_building_occupant() {
        *orientation = b.get_orientation();
    } else if let Some(p) = u.as_prop_occupant() {
        *orientation = p.get_orientation().cast_signed();
        *state = p.get_state();
    } else if let Some(f) = u.as_flora_occupant() {
        *orientation = f.get_orientation();
        *state = f.get_state().cast_unsigned();
    } else if let Some(l) = u.as_landfill_occupant() {
        *orientation = l.get_orientation();
    } else if let Some(f) = u.as_foundation_occupant() {
        *orientation = f.get_orientation();
    }
}

/// Gets the occupant's property holder via `AsPropertyHolder` and uses `IsFlagSet(0x80)` as the night flag, returning the first ID or 0.
/// Returns 0 when there is no property holder.
pub fn get_model_instance_id_occupant(
    o: &dyn OccupantInterface,
    zoom: i32,
    rotation: i32,
    offset: i32,
    ignore_offset: bool,
    out_first: Option<&mut u32>,
    out_second: Option<&mut u32>,
) -> u32 {
    let Some(h) = o.as_property_holder() else { return 0 };
    let night = o.is_flag_set(128);
    let mut v = Vec::new();
    get_all_model_instance_ids_holder(
        &mut v,
        None,
        &*h,
        night,
        zoom,
        rotation,
        offset,
        ignore_offset,
        0,
        out_first,
        out_second,
    );
    v.first().copied().unwrap_or(0)
}

/// If there is no property holder, the vectors are left unchanged.
#[allow(clippy::too_many_arguments)]
pub fn get_all_model_instance_ids_occupant(
    out: &mut Vec<u32>,
    floats: Option<&mut Vec<f32>>,
    o: &dyn OccupantInterface,
    zoom: i32,
    rotation: i32,
    offset: i32,
    ignore_offset: bool,
    start_index: u32,
    out_first: Option<&mut u32>,
    out_second: Option<&mut u32>,
) {
    let Some(h) = o.as_property_holder() else { return };
    let night = o.is_flag_set(128);
    get_all_model_instance_ids_holder(
        out,
        floats,
        &*h,
        night,
        zoom,
        rotation,
        offset,
        ignore_offset,
        start_index,
        out_first,
        out_second,
    );
}

pub fn foundation_occupant_uses_building_style_models(o: &dyn OccupantInterface) -> bool {
    let Some(h) = o.as_property_holder() else { return false };
    if h.has_property(0xe982_2d62) {
        return false;
    }
    !h.has_property(0x68fc_ff37)
}

pub fn occupant_uses_building_style_models(o: &dyn OccupantInterface) -> bool {
    let Some(h) = o.as_property_holder() else { return false };
    if h.has_property(0xe982_2d62) {
        return false;
    }
    h.has_property(0x2781_2821)
        || h.has_property(0x2781_2820)
        || h.has_property(0x2781_2822)
        || h.has_property(0x2781_2823)
        || h.has_property(0x2781_2824)
}

/// The prop occupant (QI 0x2977aa47) when the occupant is a building (type 0xa823821e) whose
/// exemplar lacks 0x4a70d491: `None` = take the first class, `Some(None)` = QI failed.
// Three outcomes: not a prop with a model class, a prop that is gone, and the prop itself.
#[allow(clippy::option_option)]
fn model_class_prop(
    o: &dyn OccupantInterface,
    h: &dyn PropertyHolderInterface,
) -> Option<Option<std::rc::Rc<dyn PropOccupantInterface>>> {
    if o.get_type() == 0xa823_821e && !h.has_property(0x4a70_d491) { Some(o.as_prop_occupant()) } else { None }
}

/// Reads property 0xea123cef: either a single class, or (state, class) pairs looked up by the prop's `GetState`.
pub fn get_occupant_model_class(o: &dyn OccupantInterface) -> u32 {
    let Some(h) = o.as_property_holder() else { return 0 };
    let mut v = Vec::new();
    if !get_property_vec(&*h, 0xea12_3cef, &mut v) {
        return 0;
    }
    match model_class_prop(o, &*h) {
        None => v.first().copied().unwrap_or(0),
        Some(None) => 0,
        Some(Some(p)) => {
            let state = p.get_state();
            if v.len() == 1 {
                if state == 0 { v[0] } else { 0 }
            } else if v.len() & 1 == 0 {
                (0..v.len()).step_by(2).find(|&i| v[i] == state).map_or(0, |i| v[i + 1])
            } else {
                0
            }
        }
    }
}

/// For a prop, only the odd-indexed entries of the pairs are matched; the state is not read.
pub fn has_occupant_model_class(o: &dyn OccupantInterface, classes: &[u32]) -> bool {
    let Some(h) = o.as_property_holder() else { return false };
    let mut v = Vec::new();
    if !get_property_vec(&*h, 0xea12_3cef, &mut v) {
        return false;
    }
    match model_class_prop(o, &*h) {
        None => !v.is_empty() && classes.contains(&v[0]),
        Some(None) => false,
        Some(Some(_p)) => {
            if v.len() == 1 && classes.contains(&v[0]) {
                return true;
            }
            v.len() & 1 == 0 && (0..v.len()).step_by(2).any(|i| classes.contains(&v[i | 1]))
        }
    }
}

#[cfg(test)]
mod tests_model_ids;
