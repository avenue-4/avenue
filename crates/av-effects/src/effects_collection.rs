//! A collection of effect descriptions. For each kind of description it keeps a name index (a hash map with libc++-compatible ordering, `framework::libcxx`) and a vector of records. The effect index is a multimap: one name can map to several effects that differ by id (the effect's `id` field).
//! The collection's the interface lookup and the reference count are not implemented here. The derived resource implements `EffectsCollectionInterface` and forwards to the inherent methods. State lives in a `RefCell` because the interface takes `&self`.
//! Particle and dynamic particle records are `Rc<RefCell<..>>`, so the Rc owns them and no intrusive count is touched. Component descriptions come from outside, so their intrusive count is maintained: a reference is added on store and released on replace and on drop.
//! The lower-cased key scratch string is kept as a field.
//! Calling the `AddToCollection` family with `this == a2` is not supported, because it would double-borrow the `RefCell`.

use std::cell::RefCell;
use std::rc::Rc;

use av_iface::types::DynamicParticleDescriptionData;
use av_iface::*;
use framework::libcxx::{UnorderedMap, UnorderedMultiMap};

use crate::effects_parser::{DecalDescription, LightDescription, ShakeDescription};
use crate::misc_effect_definitions::FxEffectDescription;
use crate::particles_description::FxParticlesDescription;

/// Number of component description kinds: one table per kind, created in the constructor. A component of type `t` goes to index `t - 3`.
pub const COMPONENT_KINDS: usize = 13;

/// `CameraParameters` (sizeof 0x28): the record lives in av_iface (the EffectsCollectionInterface
/// interface takes it by type).
pub use av_iface::CameraParameters as CameraParams;

pub use av_iface::types::FxMessageTriggerDescription as MessageTriggerDescription;
use framework::cast::*;

/// Packs an effect key as `a4 << 32 | a3`: `a4` in the high 32 bits and `a3` in the low 32 bits.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct EffectKey {
    pub low: u32,
    pub high: u32,
}

/// Component table record: a name index and a vector of component descriptions held as intrusively reference-counted handles.
#[derive(Default)]
pub struct CompDescsRec {
    pub index: UnorderedMap<String, i32>,
    pub descs: Vec<Option<Rc<dyn ComponentDescription>>>,
}

impl Drop for CompDescsRec {
    /// `~vector<AutoRefCount<ComponentDescription>>`: Release (slot 5) of each element.
    fn drop(&mut self) {
        for d in self.descs.iter().flatten() {
            d.release();
        }
    }
}

/// The members of EffectsCollection (sizeof 0x220), in the original's order.
pub struct CollectionState {
    /// Effect names (multimap use) -> index into `effects`.
    pub effect_index: UnorderedMultiMap<String, i32>,
    /// A list of effect descriptions.
    pub effects: Vec<FxEffectDescription>,
    pub particle_index: UnorderedMap<String, i32>,
    pub particles: Vec<Rc<FxParticlesDescription>>,
    pub dynamic_index: UnorderedMap<String, i32>,
    pub dynamics: Vec<Rc<RefCell<DynamicParticleDescriptionData>>>,
    pub decal_index: UnorderedMap<String, i32>,
    pub decals: Vec<DecalDescription>,
    pub shake_index: UnorderedMap<String, i32>,
    pub shakes: Vec<ShakeDescription>,
    pub light_index: UnorderedMap<String, i32>,
    pub lights: Vec<LightDescription>,
    /// A list of component descriptions (13 entries).
    pub components: Vec<CompDescsRec>,
    /// Camera params were set.
    pub camera_set: u8,
    /// Camera parameters.
    pub camera: CameraParams,
    /// A list of pairs of a string and an effect key.
    pub bindings: Vec<(String, EffectKey)>,
    /// A list of message trigger descriptions.
    pub triggers: Vec<MessageTriggerDescription>,
    /// `AddToCollection` merges by names when set (zeroed by the constructor's memset).
    pub merge_by_names: u8,
    /// A string: the lower-cased key scratch.
    pub key: String,
}

pub struct EffectsCollection {
    pub s: RefCell<CollectionState>,
}

impl Default for EffectsCollection {
    fn default() -> Self {
        Self::new()
    }
}

/// `std::transform(s.begin(), s.end(), s.begin(), tolower)` over `signed char`: the C locale
/// only maps 'A'..'Z'.
fn lower_in_place(s: &mut str) {
    s.make_ascii_lowercase();
}

/// `key.assign(name)` and the tolower loop that opens every lookup.
fn set_key(st: &mut CollectionState, name: &str) {
    st.key.clear();
    st.key.push_str(name);
    lower_in_place(&mut st.key);
}

/// Returns the index of the first entry under the key whose effect has id `id`, or -1 if there is none.
fn find_effect_with_id(
    index: &UnorderedMultiMap<String, i32>,
    effects: &[FxEffectDescription],
    key: &str,
    id: u32,
) -> i32 {
    for &v in index.get_all(key) {
        if effects[v.wrap::<usize>()].value == id {
            return v;
        }
    }
    -1
}

impl EffectsCollection {
    /// Creates an empty collection: six empty hash tables with max load factor 1.0, empty vectors, thirteen component tables, default camera parameters, an empty trigger vector, and zeroed bindings and f200 state (49 bytes).
    pub fn new() -> Self {
        let mut components = Vec::with_capacity(COMPONENT_KINDS);
        components.resize_with(COMPONENT_KINDS, CompDescsRec::default);
        EffectsCollection {
            s: RefCell::new(CollectionState {
                effect_index: UnorderedMultiMap::new(),
                effects: Vec::new(),
                particle_index: UnorderedMap::new(),
                particles: Vec::new(),
                dynamic_index: UnorderedMap::new(),
                dynamics: Vec::new(),
                decal_index: UnorderedMap::new(),
                decals: Vec::new(),
                shake_index: UnorderedMap::new(),
                shakes: Vec::new(),
                light_index: UnorderedMap::new(),
                lights: Vec::new(),
                components,
                camera_set: 0,
                camera: CameraParams::new(),
                bindings: Vec::new(),
                triggers: Vec::new(),
                merge_by_names: 0,
                key: String::new(),
            }),
        }
    }

    /// Starts a collection: clears the triggers and bindings and resets the camera flag.
    pub fn begin_collection(&self) {
        let mut st = self.s.borrow_mut();
        st.triggers.clear();
        st.bindings.clear();
        st.camera_set = 0;
    }

    /// Does nothing.
    pub fn end_collection(&self) {}

    /// Adds a particle description under `name`. A new name gets the next index and a newly allocated description is pushed; the stored description is then overwritten with a copy of `d`.
    pub fn add_particle_description(&self, name: &str, d: &FxParticlesDescription) {
        let mut st = self.s.borrow_mut();
        set_key(&mut st, name);
        let st = &mut *st;
        let idx = if let Some(&i) = st.particle_index.get(st.key.as_str()) {
            i
        } else {
            let n = st.particles.len().trunc::<i32>();
            *st.particle_index.get_or_insert_with(st.key.clone(), || 0) = n;
            st.particles.push(Rc::new(FxParticlesDescription::new()));
            n
        };
        // Unlike the original game, the effects keep the stored description (a reference-counted
        // description) as an `Rc`, so `operator=` writes in place only while nobody else holds it;
        // otherwise the slot gets a fresh copy and the live effects keep the old values until
        // recreated (the collection is filled at load, before any effect exists).
        let slot = &mut st.particles[idx.wrap::<usize>()];
        if let Some(p) = Rc::get_mut(slot) {
            p.assign(d);
        } else {
            let mut p = FxParticlesDescription::new();
            p.assign(d);
            *slot = Rc::new(p);
        }
    }

    /// Returns false when the name is unknown. A `None` output only reports whether the name exists.
    pub fn get_particle_description(&self, name: &str, out: Option<&mut FxParticlesDescription>) -> bool {
        let mut st = self.s.borrow_mut();
        set_key(&mut st, name);
        let Some(&i) = st.particle_index.get(st.key.as_str()) else { return false };
        if let Some(out) = out {
            out.assign(&st.particles[i.wrap::<usize>()]);
        }
        true
    }

    /// Adds a dynamic particle description under `name`, in the same way as `add_particle_description`.
    pub fn add_dynamic_particle_description(&self, name: &str, d: &DynamicParticleDescriptionData) {
        let mut st = self.s.borrow_mut();
        set_key(&mut st, name);
        let st = &mut *st;
        let idx = if let Some(&i) = st.dynamic_index.get(st.key.as_str()) {
            i
        } else {
            let n = st.dynamics.len().trunc::<i32>();
            *st.dynamic_index.get_or_insert_with(st.key.clone(), || 0) = n;
            st.dynamics.push(Rc::new(RefCell::new(DynamicParticleDescriptionData::new())));
            n
        };
        st.dynamics[idx.wrap::<usize>()].borrow_mut().operator_assign(d);
    }

    /// Looks up a dynamic particle description by name and copies it into `out` when given.
    pub fn get_dynamic_particle_description(
        &self,
        name: &str,
        out: Option<&mut DynamicParticleDescriptionData>,
    ) -> bool {
        let mut st = self.s.borrow_mut();
        set_key(&mut st, name);
        let Some(&i) = st.dynamic_index.get(st.key.as_str()) else { return false };
        if let Some(out) = out {
            out.operator_assign(&st.dynamics[i.wrap::<usize>()].borrow());
        }
        true
    }

    /// Adds a decal description. A new name grows the table by one default record and maps to the new index. Every field is copied: the first 20 bytes, the five vectors, 16 bytes of trailing data and the last two fields.
    pub fn add_decal_description(&self, name: &str, d: &DecalDescription) {
        let mut st = self.s.borrow_mut();
        set_key(&mut st, name);
        let st = &mut *st;
        let idx = if let Some(&i) = st.decal_index.get(st.key.as_str()) {
            i
        } else {
            let n = st.decals.len().trunc::<i32>();
            st.decals.resize((n + 1).wrap::<usize>(), DecalDescription::new());
            *st.decal_index.get_or_insert_with(st.key.clone(), || 0) = n;
            n
        };
        st.decals[idx.wrap::<usize>()].clone_from(d);
    }

    /// Looks up a decal description by name and copies it into `out` when given.
    pub fn get_decal_description(&self, name: &str, out: Option<&mut DecalDescription>) -> bool {
        let mut st = self.s.borrow_mut();
        set_key(&mut st, name);
        let Some(&i) = st.decal_index.get(st.key.as_str()) else { return false };
        if let Some(out) = out {
            out.clone_from(&st.decals[i.wrap::<usize>()]);
        }
        true
    }

    /// Adds a shake description. A new name grows the table. Every field is copied: both fields of the leading qword, the two vectors, and both fields of the trailing qword.
    pub fn add_shake_description(&self, name: &str, d: &ShakeDescription) {
        let mut st = self.s.borrow_mut();
        set_key(&mut st, name);
        let st = &mut *st;
        let idx = if let Some(&i) = st.shake_index.get(st.key.as_str()) {
            i
        } else {
            let n = st.shakes.len().trunc::<i32>();
            st.shakes.resize((n + 1).wrap::<usize>(), ShakeDescription::default());
            *st.shake_index.get_or_insert_with(st.key.clone(), || 0) = n;
            n
        };
        st.shakes[idx.wrap::<usize>()].clone_from(d);
    }

    /// Looks up a shake description by name and copies it into `out` when given.
    pub fn get_shake_description(&self, name: &str, out: Option<&mut ShakeDescription>) -> bool {
        let mut st = self.s.borrow_mut();
        set_key(&mut st, name);
        let Some(&i) = st.shake_index.get(st.key.as_str()) else { return false };
        if let Some(out) = out {
            out.clone_from(&st.shakes[i.wrap::<usize>()]);
        }
        true
    }

    /// Adds a light description. A new name grows the table. Copies the two vectors and the trailing dword field.
    pub fn add_light_description(&self, name: &str, d: &LightDescription) {
        let mut st = self.s.borrow_mut();
        set_key(&mut st, name);
        let st = &mut *st;
        let idx = if let Some(&i) = st.light_index.get(st.key.as_str()) {
            i
        } else {
            let n = st.lights.len().trunc::<i32>();
            st.lights.resize((n + 1).wrap::<usize>(), LightDescription::default());
            *st.light_index.get_or_insert_with(st.key.clone(), || 0) = n;
            n
        };
        st.lights[idx.wrap::<usize>()].clone_from(d);
    }

    /// Looks up a light description by name and copies it into `out` when given.
    pub fn get_light_description(&self, name: &str, out: Option<&mut LightDescription>) -> bool {
        let mut st = self.s.borrow_mut();
        set_key(&mut st, name);
        let Some(&i) = st.light_index.get(st.key.as_str()) else { return false };
        if let Some(out) = out {
            out.clone_from(&st.lights[i.wrap::<usize>()]);
        }
        true
    }

    /// Adds an effect description under `name`. The effect index is a multimap: an existing entry is reused only when its effect has the same id; otherwise the table grows by one and the name is inserted pointing at the new index. Copies the leading 12 bytes, the two vectors, the trailing 12 bytes and the name, which is lower-cased when not empty.
    /// Then each description record with a negative index gets its name lower-cased and is looked up by its type: 0 particles, 1 decals, 16 dynamic particles, 3..15 the component tables, and 2 sets 0. A missing name leaves the index unchanged.
    /// Each event record gets its name lower-cased. Its flags select the table: bit 0 selects shakes, otherwise bits 2 and 3 select lights. A found name sets the record's index field.
    pub fn add_effect_description(&self, name: &str, d: &FxEffectDescription) {
        let mut st = self.s.borrow_mut();
        set_key(&mut st, name);
        let st = &mut *st;
        let mut idx = find_effect_with_id(&st.effect_index, &st.effects, &st.key, d.value);
        if idx < 0 {
            let n = st.effects.len().trunc::<i32>();
            idx = n;
            st.effects.resize((n + 1).wrap::<usize>(), FxEffectDescription::default());
            st.effect_index.insert(st.key.clone(), n);
        }
        let e = &mut st.effects[idx.wrap::<usize>()];
        e.id = d.id;
        e.value = d.value;
        e.descriptions.clone_from(&d.descriptions);
        e.events.clone_from(&d.events);
        e.int_40 = d.int_40;
        e.unused_44[0] = d.unused_44[0];
        e.unused_44[1] = d.unused_44[1];
        e.name.clone_from(&d.name);
        lower_in_place(&mut e.name);
        for r in &mut e.descriptions {
            if r.int_7c >= 0 {
                continue;
            }
            lower_in_place(&mut r.name);
            // The type is a 32-bit value; the record keeps it as a byte (zero-extended).
            let t = i32::from(r.byte_18);
            let found = match t {
                0 => st.particle_index.get(r.name.as_str()),
                1 => st.decal_index.get(r.name.as_str()),
                16 => st.dynamic_index.get(r.name.as_str()),
                2 => {
                    r.int_7c = 0;
                    continue;
                }
                _ => {
                    let k = t.wrapping_sub(3);
                    if (k.cast_unsigned()) > 12 {
                        continue;
                    }
                    st.components[k.wrap::<usize>()].index.get(r.name.as_str())
                }
            };
            if let Some(&v) = found {
                r.int_7c = v;
            }
        }
        for ev in &mut e.events {
            lower_in_place(&mut ev.name);
            let found = if ev.id & 1 != 0 {
                st.shake_index.get(ev.name.as_str())
            } else if ev.id & 0xc != 0 {
                st.light_index.get(ev.name.as_str())
            } else {
                continue;
            };
            if let Some(&v) = found {
                ev.sfx_id = v.cast_unsigned();
            }
        }
    }

    /// Looks up an effect description by name, using the first entry of that name, and copies it into `out` the same way as adding, without lower-casing the name.
    pub fn get_effect_description(&self, name: &str, out: Option<&mut FxEffectDescription>) -> bool {
        let mut st = self.s.borrow_mut();
        set_key(&mut st, name);
        let Some(&i) = st.effect_index.get_all(st.key.as_str()).next() else { return false };
        if let Some(out) = out {
            let e = &st.effects[i.wrap::<usize>()];
            out.id = e.id;
            out.value = e.value;
            out.descriptions.clone_from(&e.descriptions);
            out.events.clone_from(&e.events);
            out.int_40 = e.int_40;
            out.unused_44[0] = e.unused_44[0];
            out.unused_44[1] = e.unused_44[1];
            out.name.clone_from(&e.name);
        }
        true
    }

    /// Adds a component description to the table selected by its type (`type - 3`). A `None` name pushes the description and returns its index. A new name pushes it and maps the name to the new index. A known name replaces the stored pointer, taking a reference on the new one and releasing the old one, unless it is the same pointer. Returns the index.
    pub fn add_component_description(&self, name: Option<&str>, d: Option<&Rc<dyn ComponentDescription>>) -> i32 {
        // `p3->Type()` comes first, without a null check: a null description crashes the original.
        let t = d.map(|d| d.type_()).expect("AddComponentDescription: null description");
        let mut st = self.s.borrow_mut();
        let st = &mut *st;
        let k = (t - 3).wrap::<usize>();
        let Some(name) = name else {
            let n = st.components[k].descs.len().trunc::<i32>();
            if let Some(d) = d {
                d.add_ref();
            }
            st.components[k].descs.push(d.cloned());
            return n;
        };
        set_key(st, name);
        let rec = &mut st.components[k];
        match rec.index.get(st.key.as_str()) {
            None => {
                let n = rec.descs.len().trunc::<i32>();
                if let Some(d) = d {
                    d.add_ref();
                }
                rec.descs.push(d.cloned());
                *rec.index.get_or_insert_with(st.key.clone(), || 0) = n;
                n
            }
            Some(&i) => {
                let slot = &mut rec.descs[i.wrap::<usize>()];
                let same = match (slot.as_ref(), d) {
                    (Some(a), Some(b)) => std::ptr::addr_eq(Rc::as_ptr(a), Rc::as_ptr(b)),
                    (None, None) => true,
                    _ => false,
                };
                if same {
                    return i;
                }
                if let Some(d) = d {
                    d.add_ref();
                }
                if let Some(old) = std::mem::replace(slot, d.cloned()) {
                    old.release();
                }
                i
            }
        }
    }

    /// Looks up a component description by name in the table for `type - 3`. The stored pointer gets an added reference for the caller.
    pub fn get_component_description(
        &self,
        name: &str,
        type_: u32,
        out: Option<&mut Option<Rc<dyn ComponentDescription>>>,
    ) -> bool {
        let mut st = self.s.borrow_mut();
        set_key(&mut st, name);
        let rec = &st.components[type_.wrapping_sub(3) as usize];
        let Some(&i) = rec.index.get(st.key.as_str()) else { return false };
        if let Some(out) = out {
            let p = rec.descs[i.wrap::<usize>()].clone();
            // The original calls through the pointer without a null check.
            if let Some(p) = &p {
                p.add_ref();
            }
            *out = p;
        }
        true
    }

    /// Stores the camera parameters: the vector, the 16 bytes of camera data, and the camera-set flag.
    pub fn set_camera_params(&self, p: &CameraParams) {
        let mut st = self.s.borrow_mut();
        st.camera.zoom_heights.clone_from(&p.zoom_heights);
        st.camera.raw_words = p.raw_words;
        st.camera_set = 1;
    }

    /// Pushes an effect binding of (name, a3, a4). The name is stored as given, not lower-cased.
    pub fn add_effect_binding(&self, name: &str, group: u32, instance: u32) {
        self.s.borrow_mut().bindings.push((name.to_owned(), EffectKey { low: group, high: instance }));
    }

    /// Appends a message trigger.
    pub fn add_message_trigger(&self, t: &MessageTriggerDescription) {
        self.s.borrow_mut().triggers.push(t.clone());
    }

    /// Returns false for an unknown name. The first effect of the name gets id `a3`. The key becomes `a4` (lower-cased) when `a4` is given. If no entry under that key has an effect with id `a3`, the key is inserted pointing at this index and the result is true; otherwise the result is true only when that entry is the same effect. The old name stays in the index.
    /// The count of distinct indices is never zero for a non-empty range.
    pub fn update_effect_priority(&self, name: &str, new_id: u32, new_key: Option<&str>) -> bool {
        let mut st = self.s.borrow_mut();
        set_key(&mut st, name);
        let st = &mut *st;
        let Some(&idx) = st.effect_index.get_all(st.key.as_str()).next() else { return false };
        st.effects[idx.wrap::<usize>()].value = new_id;
        if let Some(new_key) = new_key {
            st.key.clear();
            st.key.push_str(new_key);
        }
        lower_in_place(&mut st.key);
        let found = find_effect_with_id(&st.effect_index, &st.effects, &st.key, new_id);
        if found < 0 {
            st.effect_index.insert(st.key.clone(), idx);
            true
        } else {
            found == idx
        }
    }

    /// Merges another collection into `a2`. When `a2` already has effects, the merge is by names (when the f200 set is used) or by renumbering. Otherwise every table and vector is swapped with `a2`, while the camera, its flag, f200 and the key stay in place. When this collection's camera was set, it is copied into `a2` (a2's flag is not set).
    pub fn add_to_collection(&self, target: &EffectsCollection) {
        let (has_effects, by_names) = (!target.s.borrow().effects.is_empty(), self.s.borrow().merge_by_names != 0);
        if has_effects {
            if by_names {
                self.add_to_collection_with_names(target);
            } else {
                self.add_to_collection_with_renumbering(target);
            }
            return;
        }
        let mut me = self.s.borrow_mut();
        let mut o = target.s.borrow_mut();
        let (me, o) = (&mut *me, &mut *o);
        std::mem::swap(&mut me.effect_index, &mut o.effect_index);
        std::mem::swap(&mut me.effects, &mut o.effects);
        std::mem::swap(&mut me.particle_index, &mut o.particle_index);
        std::mem::swap(&mut me.particles, &mut o.particles);
        std::mem::swap(&mut me.dynamic_index, &mut o.dynamic_index);
        std::mem::swap(&mut me.dynamics, &mut o.dynamics);
        std::mem::swap(&mut me.decal_index, &mut o.decal_index);
        std::mem::swap(&mut me.decals, &mut o.decals);
        std::mem::swap(&mut me.shake_index, &mut o.shake_index);
        std::mem::swap(&mut me.shakes, &mut o.shakes);
        std::mem::swap(&mut me.light_index, &mut o.light_index);
        std::mem::swap(&mut me.lights, &mut o.lights);
        std::mem::swap(&mut me.components, &mut o.components);
        std::mem::swap(&mut me.triggers, &mut o.triggers);
        std::mem::swap(&mut me.bindings, &mut o.bindings);
        if me.camera_set == 0 {
            return;
        }
        o.camera.zoom_heights.clone_from(&me.camera.zoom_heights);
        o.camera.raw_words = me.camera.raw_words;
    }

    /// Adds each record to `a2` through its interface, walking each name index in list order: particles, dynamic particles, decals, shakes, lights, the 13 component tables, then the effects. Triggers, bindings and the camera are not passed.
    pub fn add_to_collection_with_names(&self, target: &dyn CollectionSink) {
        let st = self.s.borrow();
        for (k, &i) in &st.particle_index {
            target.add_particle_description(k, &st.particles[i.wrap::<usize>()]);
        }
        for (k, &i) in &st.dynamic_index {
            target.add_dynamic_particle_description(k, &st.dynamics[i.wrap::<usize>()].borrow());
        }
        for (k, &i) in &st.decal_index {
            target.add_decal_description(k, &st.decals[i.wrap::<usize>()]);
        }
        for (k, &i) in &st.shake_index {
            target.add_shake_description(k, &st.shakes[i.wrap::<usize>()]);
        }
        for (k, &i) in &st.light_index {
            target.add_light_description(k, &st.lights[i.wrap::<usize>()]);
        }
        for rec in &st.components {
            for (k, &i) in &rec.index {
                target.add_component_description(Some(k), rec.descs[i.wrap::<usize>()].as_ref());
            }
        }
        for (k, &i) in &st.effect_index {
            target.add_effect_description(k, &st.effects[i.wrap::<usize>()]);
        }
    }

    /// Appends this collection's records to `a2`'s vectors: particles, dynamic particles, decals, shakes, lights and each component table. Shifts this collection's effect references by `a2`'s old counts: type 0 particles, 2 effects, 1 decals and 3..15 component tables are shifted, while dynamic particles (type 16) are not. Appends the effects.
    /// Then re-indexes each effect name in `a2`: the first node with the same id is erased and the name is inserted pointing at its index plus the old count. Appends the triggers and the bindings. The other name indexes are not merged.
    pub fn add_to_collection_with_renumbering(&self, target: &EffectsCollection) {
        let mut me = self.s.borrow_mut();
        let mut o = target.s.borrow_mut();
        let (me, o) = (&mut *me, &mut *o);
        let n_particles = o.particles.len().trunc::<i32>();
        o.particles.extend(me.particles.iter().cloned());
        o.dynamics.extend(me.dynamics.iter().cloned());
        let n_decals = o.decals.len().trunc::<i32>();
        o.decals.extend(me.decals.iter().cloned());
        let n_shakes = o.shakes.len().trunc::<i32>();
        o.shakes.extend(me.shakes.iter().cloned());
        let n_lights = o.lights.len().trunc::<i32>();
        o.lights.extend(me.lights.iter().cloned());
        let mut n_comps = vec![0i32; me.components.len()];
        for (i, rec) in me.components.iter().enumerate() {
            n_comps[i] = o.components[i].descs.len().trunc::<i32>();
            // vector<AutoRefCount>::insert: AddRef of each copy.
            for d in rec.descs.iter().flatten() {
                d.add_ref();
            }
            o.components[i].descs.extend(rec.descs.iter().cloned());
        }
        let n_effects = o.effects.len().trunc::<i32>();
        for e in &mut me.effects {
            for r in &mut e.descriptions {
                let t = i32::from(r.byte_18);
                let add = match t {
                    0 => n_particles,
                    2 => n_effects,
                    1 => n_decals,
                    _ => {
                        let k = t.wrapping_sub(3);
                        if (k.cast_unsigned()) > 12 {
                            continue;
                        }
                        n_comps[k.wrap::<usize>()]
                    }
                };
                r.int_7c = r.int_7c.wrapping_add(add);
            }
            for ev in &mut e.events {
                if ev.id & 1 != 0 {
                    ev.sfx_id = ev.sfx_id.wrapping_add(n_shakes.cast_unsigned());
                } else if ev.id & 0xc != 0 {
                    ev.sfx_id = ev.sfx_id.wrapping_add(n_lights.cast_unsigned());
                }
            }
        }
        o.effects.extend(me.effects.iter().cloned());
        for (k, &v) in &me.effect_index {
            let id = me.effects[v.wrap::<usize>()].value;
            let effects = &o.effects;
            // erase(it) of the first node of equal_range(k) whose effect has the same id: the
            // nodes of one key are adjacent in libc++'s list, so list order finds the same one.
            let mut done = false;
            o.effect_index.retain(|kk, vv| {
                if !done && kk == k && effects[(*vv).wrap::<usize>()].value == id {
                    done = true;
                    return false;
                }
                true
            });
            o.effect_index.insert(k.clone(), v + n_effects);
        }
        o.triggers.extend(me.triggers.iter().cloned());
        o.bindings.extend(me.bindings.iter().cloned());
    }
}

/// The members drop themselves. The component tables release their held descriptions when dropped.
impl Drop for EffectsCollection {
    fn drop(&mut self) {}
}

/// The `EffectsCollectionInterface` slots `AddToCollectionWithNames` calls on its target, with the
/// concrete record types (the `av_iface` trait takes them as `dyn Any`). Implemented for the
/// collection itself; EffectsResource implements it by forwarding.
pub trait CollectionSink {
    fn add_particle_description(&self, name: &str, d: &FxParticlesDescription);
    fn add_dynamic_particle_description(&self, name: &str, d: &DynamicParticleDescriptionData);
    fn add_decal_description(&self, name: &str, d: &DecalDescription);
    fn add_shake_description(&self, name: &str, d: &ShakeDescription);
    fn add_light_description(&self, name: &str, d: &LightDescription);
    fn add_component_description(&self, name: Option<&str>, d: Option<&Rc<dyn ComponentDescription>>) -> i32;
    fn add_effect_description(&self, name: &str, d: &FxEffectDescription);
}

impl CollectionSink for EffectsCollection {
    fn add_particle_description(&self, name: &str, d: &FxParticlesDescription) {
        EffectsCollection::add_particle_description(self, name, d);
    }
    fn add_dynamic_particle_description(&self, name: &str, d: &DynamicParticleDescriptionData) {
        EffectsCollection::add_dynamic_particle_description(self, name, d);
    }
    fn add_decal_description(&self, name: &str, d: &DecalDescription) {
        EffectsCollection::add_decal_description(self, name, d);
    }
    fn add_shake_description(&self, name: &str, d: &ShakeDescription) {
        EffectsCollection::add_shake_description(self, name, d);
    }
    fn add_light_description(&self, name: &str, d: &LightDescription) {
        EffectsCollection::add_light_description(self, name, d);
    }
    fn add_component_description(&self, name: Option<&str>, d: Option<&Rc<dyn ComponentDescription>>) -> i32 {
        EffectsCollection::add_component_description(self, name, d)
    }
    fn add_effect_description(&self, name: &str, d: &FxEffectDescription) {
        EffectsCollection::add_effect_description(self, name, d);
    }
}

#[cfg(test)]
mod tests;

/// Gives the collection behind an `EffectsCollectionInterface` reference. The interface is the first base of the collection, so the pointer is used as the collection itself and passed unchanged to `add_to_collection`.
/// Only the manager and the resource hold one; their concrete types supply the collection. Returns None for any other implementer, since treating it as a collection would read past a foreign object.
pub fn with_collection<R>(
    target: &Rc<dyn EffectsCollectionInterface>,
    f: impl FnOnce(&EffectsCollection) -> R,
) -> Option<R> {
    if let Some(r) = crate::effects_resource::EffectsResource::concrete(target) {
        return Some(f(&r.collection));
    }
    let m = crate::effects_manager::EffectsManager::concrete(target)?;
    Some(f(&m.collection))
}
