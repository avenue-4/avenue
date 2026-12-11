//! Keeps the city's props and flora in step with the city detail preference. Lowering it removes the lot props and flora whose lot-configuration object is a detail one; raising it plants them back, choosing a random member of each object's family with a random source seeded with -1. Both end by asking the network lot manager to redevelop every network lot.
//! The lot walk is a safe iteration over the sim's lot list (`walk_safe_lots`). The lot-configuration objects come from the networks crate's struct, the preference is read from the preferences byte view, and the occupant returned by `AddLotProp` comes from the prop manager.

use av_iface::prelude::ctx;
use std::cell::Cell;
use std::ffi::c_void;
use std::rc::Rc;

use av_iface::*;
use framework::Object;
use framework::libcxx::UnorderedSet;
use framework::random::Random;

use crate::query_helpers::walk_safe_lots;
use framework::cast::*;

pub const CLSID_CITY_DETAIL_MANAGER: u32 = 0xead4_ba36;
/// Occupant type id of the occupants the walks touch.
pub const K_TYPE_PROP: u32 = 0xa823_821e;
pub const K_TYPE_FLORA: u32 = 0x7475_8926;
/// Lot configuration object types that carry a detail prop or flora.
pub const K_LCO_TYPE_PROP: u8 = 1;
pub const K_LCO_TYPE_FLORA: u8 = 4;
/// Byte offset of the city detail setting within the preferences block.
pub const K_PREFERENCES_CITY_DETAIL_OFFSET: usize = 0xf16;

/// The city detail manager. Its reference count is the Rc's here: its last
/// release has no side effect and nothing reads it, so the `Object` defaults stand in for it.
pub struct CityDetailManager {
    /// Current setting; -1 means none has been chosen yet.
    pub detail_setting: Cell<i32>,
}

impl CityDetailManager {
    /// Creates the manager with the detail setting at -1 (not yet set) and a reference count of 0.
    pub fn new() -> Rc<Self> {
        Self::new_with(-1)
    }

    /// A manager with the given setting.
    pub fn new_with(detail_setting: i32) -> Rc<Self> {
        Rc::new(CityDetailManager { detail_setting: Cell::new(detail_setting) })
    }
}

/// The fields of a lot configuration object that the walks read: its type, its flags, and its id
/// (the lot tag of the occupant it makes).
fn lot_configuration_object_fields(o: &LotConfigObject) -> (u8, u8, u32) {
    (o.kind, o.flags_1, o.object_id)
}

/// Reads the city detail setting byte from the preferences block. The slot holds the preferences' byte view, either `PreferencesBytesInterface` from av_iface or `PreferencesBytes` from av_ui.
fn preferences_city_detail() -> u32 {
    u32::from(ctx().preferences().u8_at(K_PREFERENCES_CITY_DETAIL_OFFSET))
}

/// Adds the prop with usage 2 and returns the new occupant. The occupant-returning form, [`PropManagerInterface::add_lot_prop_rc`], carries it, since the plain interface slot only reports a bool. An implementation that does not hand the occupant out (such as a fake) yields none.
fn add_lot_prop(
    pm: &dyn PropManagerInterface,
    id: u32,
    pos: &[f32; 3],
    rotation: i32,
) -> Option<Rc<dyn OccupantInterface>> {
    pm.add_lot_prop_rc(id, pos, rotation)
}

/// Redevelops the given network lot at (x, z) through the network lot manager passed in `data`; always returns true.
pub fn adjust_network_lot_city_detail(x: u32, z: u32, lot: &Rc<dyn NetworkLotInterface>, nlm_ptr: *mut c_void) -> bool {
    // SAFETY: the walks pass a live `Rc<dyn NetworkLotManagerInterface>` as the client data.
    let nlm = unsafe { &*(nlm_ptr as *const Rc<dyn NetworkLotManagerInterface>) };
    nlm.redevelop_lot(x, z, Some(lot));
    true
}

/// Iteration callback: a prop or flora that already carries a lot tag removes its id from the set passed in `data`; always returns true.
pub fn increase_city_detail_iteration_function(o: &Rc<dyn OccupantInterface>, tag_set_ptr: *mut c_void) -> bool {
    let t = o.get_type();
    if t != K_TYPE_PROP && t != K_TYPE_FLORA {
        return true;
    }
    let mut tag = 0u32;
    if !o.get_lot_tag(&mut tag) {
        return true;
    }
    // SAFETY: IncreaseCityDetail passes its live set as the client data.
    let set = unsafe { &mut *(tag_set_ptr.cast::<UnorderedSet<u32>>()) };
    if set.contains(&tag) {
        set.remove(&tag);
    }
    true
}

/// Redevelops every network lot (the tail of both walks).
fn redevelop_network_lots() {
    let nlm = ctx().network_lot_manager();
    nlm.iterate_all_network_lots(adjust_network_lot_city_detail, &raw const nlm as *mut c_void);
}

/// A set (sized for `n`) of the object ids of a lot configuration (types 1 and 4; with
/// `skip_flag`, only those without bit 0 of the flags).
fn detail_object_ids(objs: &[Rc<LotConfigObject>], skip_flag: bool) -> UnorderedSet<u32> {
    let mut ids = UnorderedSet::new();
    ids.rehash(objs.len());
    for o in objs {
        let (kind, flags, id) = lot_configuration_object_fields(o);
        if (kind == K_LCO_TYPE_FLORA || kind == K_LCO_TYPE_PROP) && (!skip_flag || flags & 1 == 0) {
            ids.insert(id);
        }
    }
    ids
}

impl CityDetailManager {
    /// For each lot with a configuration, removes props and flora whose lot tag is not one of the configuration's detail objects. Flora is demolished and props are removed.
    pub fn reduce_city_detail(&self) {
        let city = ctx().city();
        let lot_manager = city.get_lot_manager();
        city.get_occupant_manager();
        city.get_flora_simulator();
        city.get_prop_manager();
        city.get_lot_developer();
        let lot_manager = lot_manager.expect("GetLotManager is dereferenced unchecked");
        // The out slot of GetLotTag is one frame word, reused.
        let mut tag = 0u32;
        // Walks the lot list with a safe iterator (`walk_safe_lots`), releasing the iterator at the end.
        walk_safe_lots(&*lot_manager, |lot| {
            let Some(cfg) = lot.get_lot_configuration() else { return };
            let objs = cfg.get_lot_configuration_object_array();
            let ids = detail_object_ids(&objs, false);
            let mut occupants = Vec::new();
            lot.get_lot_occupants(&mut occupants);
            for o in &occupants {
                let t = o.get_type();
                if t == K_TYPE_FLORA {
                    if o.get_lot_tag(&mut tag) && !ids.contains(&tag) {
                        let flora = city.get_flora_simulator().expect("GetFloraSimulator");
                        flora.demolish_flora_occupant(Some(o), 0);
                    }
                } else if t == K_TYPE_PROP && o.get_lot_tag(&mut tag) && !ids.contains(&tag) {
                    let props = city.get_prop_manager().expect("GetPropManager");
                    props.remove_prop_a(Some(o));
                }
                // occupant->Release(): the list's drop.
            }
        });
        redevelop_network_lots();
    }

    /// For each lot with a configuration, restores every detail object (types 1 and 4, skipping those with bit 0 of the flags byte at offset 1 set) whose id no occupant in the lot's cells carries. The lot developer places the object, and the configuration manager lists its candidates; one is picked uniformly at random with a random source seeded with -1. Props are added via `add_lot_prop`, flora via the flora add path, and the result is tagged with the object's id.
    pub fn increase_city_detail(&self) {
        let city = ctx().city();
        let lot_manager = city.get_lot_manager();
        let occupant_manager = city.get_occupant_manager();
        let flora = city.get_flora_simulator();
        let lot_configurations = city.get_lot_configuration_manager();
        let lot_developer = city.get_lot_developer();
        let props = city.get_prop_manager();
        let mut random = Random::new(u32::MAX);
        let lot_manager = lot_manager.expect("GetLotManager is dereferenced unchecked");
        // A frame word GetPositionForLotConfigurationObject writes (uninitialized at first).
        let mut rotation = 0i32;
        walk_safe_lots(&*lot_manager, |lot| {
            let Some(cfg) = lot.get_lot_configuration() else { return };
            let objs = cfg.get_lot_configuration_object_array();
            let mut ids = detail_object_ids(&objs, true);
            let mut rect = GridRect::<i32> { x1: 0, y1: 0, x2: 0, y2: 0 };
            lot.get_bounding_rect(&mut rect);
            let min = [rect.x1, rect.y1];
            let max = [rect.x2, rect.y2];
            occupant_manager.as_ref().expect("GetOccupantManager").iterate_occupants_by_standard_city_cell(
                increase_city_detail_iteration_function,
                (&raw mut ids).cast::<c_void>(),
                Some(&min),
                Some(&max),
                0,
            );
            for o in objs.iter() {
                let (kind, _, id) = lot_configuration_object_fields(o);
                if !ids.contains(&id) {
                    continue;
                }
                let mut pos = [0.0f32; 3];
                lot_developer.as_ref().expect("GetLotDeveloper").get_position_for_lot_configuration_object(
                    Some(&lot),
                    Some(&cfg),
                    o,
                    &mut pos,
                    &mut rotation,
                );
                let mut candidates: Vec<u32> = Vec::new();
                lot_configurations
                    .as_ref()
                    .expect("GetLotConfigurationManager")
                    .get_object_id_array(Some(&**o), &mut candidates);
                if candidates.is_empty() {
                    continue;
                }
                let pick = candidates[random.random_uint32_uniform(candidates.len().trunc::<u32>()) as usize];
                if pick == 0 {
                    continue;
                }
                let made = match kind {
                    K_LCO_TYPE_PROP => add_lot_prop(&**props.as_ref().expect("GetPropManager"), pick, &pos, rotation),
                    K_LCO_TYPE_FLORA => {
                        flora.as_ref().expect("GetFloraSimulator").add_new_flora_occupant_at(pick, &mut pos, false)
                    }
                    _ => None,
                };
                if let Some(occupant) = made {
                    occupant.set_lot_tag(id);
                }
            }
        });
        redevelop_network_lots();
    }
}

impl Object for CityDetailManager {
    // Answers the serializable, unknown (id 1) and city detail manager interface queries, adding a reference to each returned interface. AddRef and Release only adjust the reference count; the object is dropped when the last Rc goes.
    framework::interfaces! { CityDetailManager {
        dyn Serializable,
        dyn Object,
        dyn CityDetailManagerInterface,
    } }
}

impl CityDetailManagerInterface for CityDetailManager {
    /// If a setting was already taken, a lower preference reduces the detail and a higher one increases it (compared as unsigned); then the preference becomes the setting.
    fn init(&self) -> bool {
        let pref = preferences_city_detail();
        let ds = self.detail_setting.get();
        if ds != -1 {
            if pref < ds.cast_unsigned() {
                self.reduce_city_detail();
            } else if pref > ds.cast_unsigned() {
                self.increase_city_detail();
            }
        }
        self.detail_setting.set(pref.cast_signed());
        true
    }
    /// Nothing to tear down; always returns true.
    fn shutdown(&self) -> bool {
        true
    }
    /// Returns the stored detail setting.
    fn get_detail_setting(&self) -> i32 {
        self.detail_setting.get()
    }
}

impl Serializable for CityDetailManager {
    /// Serializes by writing a version word of 0, then the detail setting.
    fn write(&self, s: &dyn OStream) -> bool {
        s.set_uint32(0);
        s.set_uint32(self.detail_setting.get().cast_unsigned());
        true
    }
    /// Reads the detail setting; a version other than 0 fails the read. The version word is initialised to 0, so a failed read leaves a defined value rather than garbage.
    fn read(&self, s: &dyn IStream) -> bool {
        let mut version = 0u32;
        s.get_uint32(&mut version);
        if version != 0 {
            return false;
        }
        let mut v = self.detail_setting.get().cast_unsigned();
        s.get_uint32(&mut v);
        self.detail_setting.set(v.cast_signed());
        true
    }
    framework::gzclsid! {
        /// Returns the class id for the city detail manager.
        return CLSID_CITY_DETAIL_MANAGER
    }
}

// Nothing beyond dropping the struct's own fields.

#[cfg(test)]
mod tests_behaviour;
